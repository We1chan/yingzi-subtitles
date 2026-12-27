//! Line-oriented local inference worker. Kept in its own process so an
//! interrupted GPU job can be cancelled without taking down the editor.
mod audio;
mod tokenizer;

use anyhow::{bail, ensure, Context, Result};
use audio::Audio;
use libloading::Library;
use serde_json::{json, Value};
use std::{
    ffi::{c_char, CStr, CString},
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    time::Instant,
};
use tokenizer::Tokenizer;

struct Backend {
    library: Library,
    vocab: Option<Tokenizer>,
    align_vocab: Option<(PathBuf, Tokenizer)>,
    batch: usize,
}
impl Backend {
    fn load() -> Result<Self> {
        let path = std::env::current_exe()?.with_file_name("yingzi_torch.dll");
        // SAFETY: the companion library is built with the application and
        // loaded by absolute path. Keep it alive until the worker exits.
        let library = unsafe { Library::new(&path) }
            .with_context(|| format!("无法加载 {}，请检查原生运行库", path.display()))?;
        Ok(Self {
            library,
            vocab: None,
            align_vocab: None,
            batch: 4,
        })
    }
    fn call(&self, req: Value, pcm: &[f32]) -> Result<Value> {
        type Run = unsafe extern "C" fn(*const c_char, *const f32, usize) -> *const c_char;
        let request = CString::new(serde_json::to_vec(&req)?)?;
        // SAFETY: input buffers live until the synchronous call returns.
        // Copy the thread-local reply before issuing another request.
        let result: Value = unsafe {
            let run = self.library.get::<Run>(b"yingzi_infer\0")?;
            let reply = run(request.as_ptr(), pcm.as_ptr(), pcm.len());
            ensure!(!reply.is_null(), "原生推理未返回结果");
            serde_json::from_slice(CStr::from_ptr(reply).to_bytes())?
        };
        if let Some(err) = result["error"].as_str() {
            bail!("{err}");
        }
        Ok(result)
    }

    fn dispatch(&mut self, req: Value, stats: &mut Value) -> Result<Value> {
        let kind = req["kind"].as_str().context("缺少请求类型")?;
        if kind == "warm" {
            return self.call(req, &[]);
        }
        let mut src = Audio::open(&req)?;
        let mut pcm = Vec::new();
        let num = |x: &Value| x.as_f64().context("时间无效");
        if kind == "vad" {
            let ranges: Vec<(f64, f64)> = serde_json::from_value(req["ranges"].clone())?;
            ensure!(
                !ranges.is_empty() && ranges.len() <= 4,
                "人声检测应包含 1 到 4 个区间"
            );
            let lengths = ranges
                .iter()
                .map(|&(a, b)| src.read(a, b, &mut pcm))
                .collect::<Result<Vec<_>>>()?;
            let data = self.call(json!({"kind":kind,"lengths":lengths}), &pcm)?;
            let prob: Vec<Vec<f64>> = serde_json::from_value(data)?;
            ensure!(prob.len() == lengths.len(), "人声检测结果不完整");
            let spans: Vec<_> = prob
                .iter()
                .zip(lengths)
                .map(|(p, n)| audio::speech(p, n))
                .collect();
            return Ok(json!(spans));
        }
        if kind == "speaker" {
            let ranges: Vec<(f64, f64)> = serde_json::from_value(req["intervals"].clone())?;
            let mut features = Vec::<Vec<f32>>::new();
            for chunk in ranges.chunks(32) {
                pcm.clear();
                let lengths = chunk
                    .iter()
                    .map(|&(a, b)| src.read(a, b.min(a + 15.), &mut pcm))
                    .collect::<Result<Vec<_>>>()?;
                let data = self.call(json!({"kind":kind,"lengths":lengths}), &pcm)?;
                let rows: Vec<Vec<f32>> = serde_json::from_value(data)?;
                features.extend(rows);
            }
            let count = req["count"].as_u64().unwrap_or(1) as usize;
            return Ok(json!(audio::groups(&features, count)));
        }
        ensure!(matches!(kind, "asr" | "align"), "未知推理请求");
        let rows = req["rows"].as_array().context("缺少音频片段")?;
        ensure!(
            !rows.is_empty() && rows.len() <= 4,
            "推理批量应在 1 到 4 之间"
        );
        let mut lengths = Vec::new();
        let mut tokens = Vec::new();
        let mut units = Vec::new();
        let language = req["language"].as_str().unwrap_or_default();
        let model = if kind == "asr" {
            let model = Path::new("models/Qwen3-ASR-1.7B");
            if self.vocab.is_none() {
                self.vocab = Some(Tokenizer::load(model)?);
            }
            let prompt = self
                .vocab
                .as_ref()
                .unwrap()
                .prompt(req["context"].as_str().unwrap_or_default(), language)?;
            for row in rows {
                lengths.push(src.read(num(&row[0])?, num(&row[1])?, &mut pcm)?);
                tokens.push(prompt.clone());
            }
            model.to_owned()
        } else {
            let model = PathBuf::from(
                req["align_model"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("models/Qwen3-ForcedAligner-0.6B"),
            );
            if self.align_vocab.as_ref().is_none_or(|(p, _)| p != &model) {
                self.align_vocab = Some((model.clone(), Tokenizer::load(&model)?));
            }
            let vocab = &self.align_vocab.as_ref().unwrap().1;
            for row in rows {
                let words = tokenizer::words(
                    row["text"].as_str().context("缺少对齐文本")?,
                    row["language"].as_str().unwrap_or_default(),
                );
                lengths.push(src.read(num(&row["start"])?, num(&row["end"])?, &mut pcm)?);
                tokens.push(vocab.align_tokens(&words));
                units.push(words);
            }
            model
        };
        // Match Qwen's padding boundaries. The mel frame at the right edge
        // depends on the longest waveform in the batch, even when later masked.
        // Alignment is a single pass and gains little from larger long batches.
        let mut limit = if req["device"] == "cpu" {
            1
        } else if kind == "align" && lengths.iter().any(|&n| n > 16 * audio::RATE) {
            2
        } else {
            4
        };
        let mut offset = 0;
        let mut ids = Vec::<Vec<u32>>::new();
        let mut modes = vec![];
        while ids.len() < lengths.len() {
            let rows = ids.len()..lengths.len().min(ids.len() + limit.min(self.batch));
            let (lens, prompts) = (&lengths[rows.clone()], &tokens[rows]);
            let end = offset + lens.iter().sum::<usize>();
            let mut response = self.call(
                json!({
                    "kind":kind,"model":model,"lengths":lens,"tokens":prompts,"device":req["device"]
                }),
                &pcm[offset..end],
            )?;
            // The library declined this batch without a result. After running
            // out of memory, later requests keep the smaller size as well.
            if let Some(n) = response["retry"].as_u64() {
                limit = (n as usize).max(1);
                if response["oom"] == true && limit < lens.len() {
                    self.batch = limit;
                }
                continue;
            }
            offset = end;
            stats["device"] = response["device"].take();
            modes.push(response["graph"].take());
            let data: Vec<Vec<u32>> = serde_json::from_value(response["ids"].take())?;
            ensure!(data.len() == lens.len(), "模型返回的片段数不匹配");
            ids.extend(data);
        }
        stats["graph"] = json!(modes);
        if kind == "asr" {
            let vocab = self.vocab.as_ref().unwrap();
            let data: Vec<_> = ids.iter().map(|v| vocab.transcript(v, language)).collect();
            Ok(json!(data))
        } else {
            let times = units
                .into_iter()
                .zip(ids)
                .map(|(w, t)| tokenizer::align(w, t))
                .collect::<Result<Vec<_>>>()?;
            Ok(json!(times))
        }
    }
}

fn main() -> Result<()> {
    let mut backend = Backend::load();
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let now = Instant::now();
        let mut stats = json!({"backend":"native"});
        let result = match &mut backend {
            Ok(worker) => serde_json::from_str(&line)
                .map_err(anyhow::Error::from)
                .and_then(|req| worker.dispatch(req, &mut stats)),
            Err(e) => Err(anyhow::anyhow!("{e:#}")),
        };
        stats["ms"] = json!(now.elapsed().as_millis());
        let reply = match result {
            Ok(data) => json!({"data":data,"stats":stats}),
            Err(e) => json!({"error":format!("{e:#}"),"stats":stats}),
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    if let Ok(worker) = backend {
        let _ = worker.call(json!({"kind":"release"}), &[]);
        // LibTorch keeps process-wide thread pools. Unloading its DLLs via
        // FreeLibrary on Windows can deadlock while the loader lock is held.
        // Let the OS unload them on exit, after releasing all model sessions.
        std::mem::forget(worker.library);
    }
    Ok(())
}
