use super::{doc::*, formats, media::*, pipeline::*, timeline::*};
use anyhow::Result;
use serde_json::json;
use std::{fs, path::Path, sync::Arc};

#[test]
#[ignore = "Requires the local CPU models and sample, never calls a network API"]
fn real_models() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let mut doc = Doc::create(
        tmp.path(),
        &root.join("tests/fixtures/chinese.wav"),
        json!({"device":"cpu","language":"Chinese","track":0,"bilingual":false}),
    )?;
    let r = Runner::new(root, Arc::new(|_, s| println!("{s}")))?;
    let key = identity(&doc, root, &r.config)?;
    assert_eq!(key["inference_backend"], "native-v1");
    r.generate(&mut doc, false, false)?;
    assert!(!doc.cues.is_empty());
    validate(&doc.cues)?;
    let mut sample = doc.clone();
    sample.cues = vec![
        Cue::new(0., 1.2, "一", "Chinese"),
        Cue::new(1.2, 2.4, "二", "Chinese"),
        Cue::new(2.4, 3.8, "三", "Chinese"),
    ];
    let labeled = r.speakers(&sample, 2)?;
    assert_eq!(
        labeled
            .iter()
            .map(|x| &x.speaker)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        2
    );
    let rec = r.rerun(&doc, &[0], false)?;
    assert_eq!(rec.len(), doc.cues.len());
    assert!(doc.cache().join("segments.sqlite3").is_file());
    r.generate(&mut doc, true, false)?;
    assert_eq!(doc.cues, resegment(&doc)?);
    Ok(())
}
#[test]
#[ignore = "Read-only benchmark of local completed caches"]
fn library_check() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in library(root, false) {
        let doc = Doc::load(&path)?;
        let Some(wav) = cached_audio(&doc) else {
            continue;
        };
        if doc.cues.is_empty() {
            continue;
        }
        let mut times = vec![];
        for c in doc.cues.iter().step_by(13).take(100) {
            let now = std::time::Instant::now();
            assert_eq!(
                peaks(&wav, (c.start - 2.).max(0.), c.end + 2., 500)?.len(),
                500
            );
            times.push(now.elapsed().as_micros());
        }
        times.sort();
        let now = std::time::Instant::now();
        let v = resegment(&doc)?;
        if let Some(folder) = std::env::var_os("YINGZI_PARITY_FIXTURES") {
            let state: State = serde_json::from_value(read_json(&doc.cache().join("state.json"))?)?;
            for (mode, prefix) in [("smart", "parity"), ("fixed", "fixed")] {
                let mut opts = doc.options.clone();
                opts["segmentation_mode"] = json!(mode);
                let got = segment(&state, &opts)?;
                let expected: Vec<Cue> = serde_json::from_slice(&fs::read(
                    Path::new(&folder).join(format!("{prefix}-{}.json", doc.cues.len())),
                )?)?;
                let mut different = 0;
                let mut timing = 0;
                for (a, b) in got.iter().zip(&expected) {
                    if a.text != b.text || a.language != b.language {
                        different += 1;
                    }
                    if ms(a.start) != ms(b.start) || ms(a.end) != ms(b.end) {
                        timing += 1;
                    }
                }
                println!(
                    "{prefix}: expected {} · got {} · text/language {different} · timing {timing}",
                    expected.len(),
                    got.len()
                );
                assert_eq!((expected.len(), different, timing), (got.len(), 0, 0));
            }
        }
        println!(
            "{} cues -> {} cues; resegmented {:?}; waveform median {} us",
            doc.cues.len(),
            v.len(),
            now.elapsed(),
            times[times.len() / 2]
        );
    }
    Ok(())
}
#[test]
fn real_export() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let v = tmp.path().join("视频 #1.mp4");
    let stop = stop_flag();
    execute(
        ff(root)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=400x240:r=24:d=3",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=3",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ])
            .arg(&v),
        &stop,
    )?;
    let mut d = Doc::create(tmp.path(), &v, json!({"video_export":{"encoder":"cpu"}}))?;
    d.cues = vec![
        Cue::new(0.25, 1.25, "你好", "Chinese"),
        Cue::new(1.75, 2.75, "世界", "Chinese"),
    ];
    let original = fs::read(&v)?;
    assert_eq!(crate::strip::frame(root, &v, 1.)?.size, [132, 112]);
    assert_eq!(crate::strip::wave(root, &v, 3., 0, &stop)?.size, [560, 56]);
    for fmt in ["mp4", "wav", "m4a", "mp3", "flac"] {
        let target = tmp.path().join(format!("片段{fmt}.{fmt}"));
        let export = Export {
            clip: false,
            target: target.clone(),
            start: 0.5,
            end: 2.5,
            mode: "original".into(),
            burn: fmt == "mp4",
            sidecar: true,
            track: 0,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        encode(root, &d, &v, &export, &stop, &|n, _| {
            seen.borrow_mut().push(n)
        })?;
        let seen = seen.into_inner();
        assert!(seen.len() > 1 && seen.is_sorted() && seen[seen.len() - 1] > 0.5);
        let info = probe(root, &target)?;
        assert!((info.duration - 2.).abs() < 0.1);
        let (c, notes) = formats::read_srt(&target.with_extension("srt"))?;
        assert!(notes.is_empty());
        assert_eq!((c[0].start, c[0].end, c[1].end), (0., 0.75, 2.));
        assert_eq!(fs::read(&v)?, original);
    }
    Ok(())
}

#[test]
fn draft_navigation_and_reopen() -> Result<()> {
    use crate::studio::{Page, Studio};
    let tmp = tempfile::tempdir()?;
    let mut d = Doc::create(
        tmp.path(),
        &tmp.path().join("试听...mp3"),
        json!({"future_setting":42}),
    )?;
    d.cues = vec![
        Cue::new(0., 1., "Hello", "English"),
        Cue::new(2., 3., "City", "English"),
    ];
    d.cues[0].translation = "你好".into();
    d.cues[0].reviewed = true;
    d.status = "complete".into();
    d.save()?;
    let path = d.path.clone();
    let mut ui = Studio::new(tmp.path().into());
    ui.open(d)?;
    ui.draft();
    ui.draft.as_mut().unwrap().end = "2.1".into();
    ui.select(1, false, false, true);
    assert!(ui.error && ui.row == 0 && ui.draft.is_some());
    assert!(ui.switch(Page::Home).is_err());
    assert_eq!(ui.page, Page::Editor);
    let draft = ui.draft.as_mut().unwrap();
    draft.end = "1.8".into();
    draft.cue.text = "Hi".into();
    ui.select(1, false, false, true);
    assert_eq!(ui.row, 1);
    assert!(ui.cues()[0].pending());
    assert!(!ui.cues()[0].reviewed);
    ui.undo(false);
    assert_eq!(ui.cues()[0].translation, "你好");
    ui.undo(true);
    ui.draft();
    ui.draft.as_mut().unwrap().cue.speaker = "小李".into();
    ui.queue_opts["language"] = json!("Chinese");
    ui.switch(Page::Home)?;
    let d = Doc::load(&path)?;
    assert_eq!(d.cues[0].end, 1.8);
    assert_eq!(d.cues[0].text, "Hi");
    assert_eq!(d.cues[1].speaker, "小李");
    assert_eq!(d.options["future_setting"], 42);
    assert_ne!(d.options["language"], "Chinese");
    assert!(!d.versions().is_empty());
    assert!(!name(&path).ends_with('.'));
    Ok(())
}

#[test]
fn preserve_and_export_edits() -> Result<()> {
    let mut cue = Cue::new(0.2, 1.8, "City 01", "English");
    cue.translation = "城市 01".into();
    cue.reviewed = true;
    cue.speaker = "A".into();
    let old = vec![cue];
    let generated = vec![Cue::new(0., 2., "City 01", "English")];
    assert_eq!(preserve(&old, generated)?, old);
    assert!(preserve(&old, vec![Cue::new(0., 2., "Another", "English")]).is_err());
    let out = replacements(&old, &[0], r"City (\d+)", "Town $1", true, false)?;
    assert_eq!(out[0].text, "Town 01");
    assert!(out[0].pending() && !out[0].reviewed);
    assert!(replacements(&old, &[0], "(", "", true, false).is_err());
    assert!(formats::render(&out, "bilingual", "srt", &json!({})).is_err());
    let ass = formats::render(
        &old,
        "bilingual",
        "ass",
        &json!({"subtitle_style":{"background_opacity":50,"x":25},"speaker_colors":{"A":"#0066cc"}}),
    )?;
    assert!(
        ass.contains(r"\pos(320.0,684.0)") && ass.contains("城市 01") && ass.contains("CC6600")
    );
    let vtt = formats::render(&old, "original", "vtt", &json!({}))?;
    assert!(vtt.starts_with("WEBVTT") && vtt.contains("00:00:00.200 --> 00:00:01.800"));
    Ok(())
}

// Cache and HTTP tests only need a valid WAV, not installed speech samples.
fn silent_wav(dir: &Path) -> Result<std::path::PathBuf> {
    let path = dir.join("audio.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec)?;
    for _ in 0..spec.sample_rate {
        writer.write_sample(0_i16)?;
    }
    writer.finalize()?;
    Ok(path)
}

#[test]
fn missing_media_uses_matching_cache_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = silent_wav(tmp.path())?;
    let mut d = Doc::create(tmp.path(), &src, json!({"track":0}))?;
    let key = identity(&d, tmp.path(), &json!({}))?;
    fs::create_dir_all(d.cache())?;
    let wav = d.cache().join("audio.wav");
    let size = fs::copy(&src, &wav)?;
    write_json(
        &d.cache().join("state.json"),
        &json!({"fingerprint":key,"audio_size":size}),
    )?;
    assert_eq!(cached_audio(&d), Some(wav.clone()));
    fs::remove_file(&src)?;
    assert_eq!(cached_audio(&d), Some(wav));
    d.options["track"] = json!(1);
    assert!(cached_audio(&d).is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn mock_providers_and_encrypted_settings() -> Result<()> {
    use crate::api::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::Mutex,
    };
    let tmp = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let mut v = settings(tmp.path())?;
    for k in [ASR, LLM] {
        v[k] = json!({"base_url":base,"model":"unit","timeout":5,"requests_per_minute":0});
    }
    v["rust_prices"] = json!({"per_minute":6,"per_million_in":1,"per_million_out":2});
    let mut keys = ["local-test-secret".into(), "local-test-secret".into()];
    save(tmp.path(), &mut v, &mut keys)?;
    assert!(!fs::read_to_string(tmp.path().join("settings.json"))?.contains("local-test-secret"));
    let mut changed = settings(tmp.path())?;
    changed[LLM]["base_url"] = json!("https://example.invalid");
    let usage = Arc::new(Mutex::new(Usage::default()));
    assert!(Api::new(&changed, LLM, usage.clone()).is_err());
    assert!(endpoint("http://example.invalid", ASR).is_err());
    let mock = std::thread::spawn(move || -> Result<()> {
        for (status, route, response) in [
            (200, "audio/transcriptions", json!({"text":""})),
            (
                200,
                "chat/completions",
                json!({"choices":[{"message":{"content":"{\"translations\":[{\"id\":1,\"text\":\"早上好\"}]}"}}]}),
            ),
            (429, "audio/transcriptions", json!({})),
            (200, "audio/transcriptions", json!({"text":"City"})),
            (
                200,
                "chat/completions",
                json!({"choices":[{"message":{"content":json!({"translations":[{"id":1,"text":"城市"}]}).to_string()}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}),
            ),
            (
                200,
                "chat/completions",
                json!({"choices":[{"message":{"content":"{\"translations\":[]}"}}]}),
            ),
            (401, "chat/completions", json!({})),
        ] {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
            let mut r = BufReader::new(&stream);
            let mut line = String::new();
            r.read_line(&mut line)?;
            assert!(line.starts_with(&format!("POST /v1/{route} ")));
            let mut len = 0;
            let mut auth = false;
            loop {
                line.clear();
                if r.read_line(&mut line)? == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse::<usize>()?;
                }
                if line
                    .to_lowercase()
                    .contains("authorization: bearer local-test-secret")
                {
                    auth = true;
                }
            }
            assert!(len > 0 && auth);
            let mut data = vec![0; len];
            r.read_exact(&mut data)?;
            if route.starts_with("audio") {
                assert!(data.windows(4).any(|b| b == b"RIFF"));
            }
            let body = response.to_string();
            write!(stream,"HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len())?;
        }
        Ok(())
    });
    let stop = stop_flag();
    let trial = prepared(&v, &["local-test-secret".into(), String::new()])?;
    let test_usage = Arc::new(Mutex::new(Usage::default()));
    assert!(test_service(&trial, ASR, test_usage.clone(), &stop)?.contains("成功"));
    assert!(test_service(&trial, LLM, test_usage.clone(), &stop)?.contains("早上好"));
    assert_eq!(test_usage.lock().unwrap().calls, 2);
    let asr = Api::new(&v, ASR, usage.clone())?;
    let fixture = silent_wav(tmp.path())?;
    let (text, lang) = asr.speech(&fixture, 0., 1., &json!({}), &stop)?;
    assert_eq!((&*text, &*lang), ("City", "English"));
    let llm = Api::new(&v, LLM, usage.clone())?;
    let cues = [Cue::new(0., 1., &text, &lang)];
    let request = || llm.chat(&cues, &[0], &json!({}), false, &stop);
    assert_eq!(request()?[&0], "城市");
    assert!(request().is_err());
    assert!(request().unwrap_err().is::<Global>());
    mock.join().unwrap()?;
    let u = usage.lock().unwrap();
    assert_eq!(u.calls, 5);
    assert!((u.cost - 0.10002).abs() < 1e-8);
    Ok(())
}

#[test]
fn gpu_encoding_failure_is_explained() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("small.mp4");
    let stop = stop_flag();
    // Below the minimum frame size of NVENC, so it fails with or without a GPU.
    execute(
        ff(root)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("color=c=blue:s=96x48:r=24:d=1")
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&src),
        &stop,
    )?;
    let mut d = Doc::create(tmp.path(), &src, json!({}))?;
    d.cues = vec![Cue::new(0., 1., "Hi", "English")];
    let mut labels = Vec::new();
    for encoder in ["nvenc", "cpu"] {
        d.options["video_export"] = json!({"encoder":encoder});
        let target = tmp.path().join(format!("{encoder}.mp4"));
        let export = Export {
            start: 0.,
            end: 1.,
            target: target.clone(),
            mode: "original".into(),
            burn: true,
            sidecar: false,
            clip: false,
            track: 0,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let note = encode(root, &d, &src, &export, &stop, &|_, s| {
            seen.borrow_mut().push(s)
        })?;
        assert!(target.is_file());
        assert_eq!(note.is_some(), encoder == "nvenc", "{note:?}");
        labels.extend(seen.into_inner());
    }
    assert!(labels.iter().any(|s| s.contains("正在用 CPU 编码")));
    Ok(())
}

#[test]
fn failed_alignment_is_estimated_and_marked() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let native = root.join("runtime-native/inference");
    for dir in [
        &native,
        &root.join("models/Qwen3-ASR-1.7B"),
        &root.join("models/align"),
    ] {
        fs::create_dir_all(dir)?;
    }
    for name in [
        "yingzi_torch.dll",
        "torch_cpu.dll",
        "c10.dll",
        "onnxruntime.dll",
        "silero_vad.onnx",
    ] {
        fs::write(native.join(name), "")?;
    }
    fs::write(root.join("models/align/config.json"), "{}")?;
    let built = cmd("rustc")
        .arg("--edition=2021")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/worker.rs"))
        .arg("-o")
        .arg(native.join("yingzi-infer.exe"))
        .status()?;
    assert!(built.success());
    let src = root.join("audio.wav");
    execute(
        ff(Path::new(env!("CARGO_MANIFEST_DIR")))
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("anullsrc=r=16000:cl=mono:d=9")
            .arg(&src),
        &stop_flag(),
    )?;
    let mut d = Doc::create(
        root,
        &src,
        json!({"recognition_backend":"qwen","language":"Chinese","bilingual":false,"device":"cpu"}),
    )?;
    let mut runner = Runner::new(root, Arc::new(|_, _| {}))?;
    runner.config = json!({"align_model":root.join("models/align")});
    runner.generate(&mut d, false, false)?;
    let check = |d: &Doc| {
        let rows: Vec<_> = d
            .cues
            .iter()
            .map(|c| (c.text.as_str(), c.estimated))
            .collect();
        assert_eq!(rows, [("好的。", false), ("气温25℃。", true)]);
    };
    check(&d);
    let mut d = Doc::load(&d.path)?;
    check(&d);
    assert_eq!(d.status, "complete");
    assert!(resegment(&d)?[1].estimated);
    // The marker is dropped from the project once no cue needs it.
    d.cues[1].estimated = false;
    d.save()?;
    assert!(Doc::load(&d.path)?.editor["rust_estimated"].is_null());
    Ok(())
}

#[test]
fn outage_stops_translation_and_keeps_finished_rows() -> Result<()> {
    use crate::api::*;
    use std::io::{BufRead, BufReader, Read, Write};
    let tmp = tempfile::tempdir()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    // Answers one request, then the service disappears.
    let mock = std::thread::spawn(move || -> Result<()> {
        let (mut stream, _) = listener.accept()?;
        drop(listener);
        let mut r = BufReader::new(&stream);
        let (mut line, mut len) = (String::new(), 0);
        while r.read_line(&mut line)? > 0 && line != "\r\n" {
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                len = n.trim().parse()?;
            }
            line.clear();
        }
        r.read_exact(&mut vec![0; len])?;
        let content = json!({"translations":[{"id":1,"text":"完成"}]}).to_string();
        let body = json!({"choices":[{"message":{"content":content}}]}).to_string();
        write!(stream,"HTTP/1.1 200 Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len())?;
        Ok(())
    });
    let mut d = Doc::create(
        tmp.path(),
        &silent_wav(tmp.path())?,
        json!({"translation_backend":"online"}),
    )?;
    d.cues = (0..40)
        .map(|i| Cue::new(i as f64, i as f64 + 0.9, &format!("Line {i}"), "English"))
        .collect();
    let mut runner = Runner::new(tmp.path(), Arc::new(|_, _| {}))?;
    let mut v = json!({ASR:{}});
    v[LLM] = json!({"base_url":base,"model":"unit","timeout":5,"requests_per_minute":0,"batch_size":1,"concurrency":1});
    runner.config = prepared(&v, &[String::new(), "local-test-secret".into()])?;
    let error = runner.translate(&mut d, &[], false).unwrap_err();
    mock.join().unwrap()?;
    assert!(error.is::<Global>());
    assert!(error.to_string().contains("无法连接服务"), "{error}");
    // One success and three failed rows with three attempts each.
    assert_eq!(runner.usage.lock().unwrap().calls, 10);
    let saved = Doc::load(&d.path)?;
    assert_eq!(saved.cues[0].translation, "完成");
    assert_eq!(saved.cues.iter().filter(|c| c.pending()).count(), 39);
    Ok(())
}

#[test]
fn missing_online_checkpoint_never_starts_a_new_request() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = silent_wav(tmp.path())?;
    let mut d = Doc::create(tmp.path(), &src, json!({"recognition_backend":"online"}))?;
    let runner = Runner::new(tmp.path(), Arc::new(|_, _| {}))?;
    let e = runner.generate(&mut d, true, false).unwrap_err();
    assert!(e.to_string().contains("检查点"));
    assert_eq!(runner.usage.lock().unwrap().calls, 0);
    assert_eq!(d.status, "draft");
    Ok(())
}

fn prepare_benchmark_audio(root: &Path, dir: &Path, zh: &Path) -> Result<()> {
    let en = dir.join("english.wav");
    extract(
        root,
        &root.join("tests/fixtures/english.wav"),
        0,
        &en,
        &stop_flag(),
    )?;
    let spec = hound::WavReader::open(zh)?.spec();
    for (name, clips, count) in [("repeat.wav", vec![zh], 12), ("mix.wav", vec![zh, &en], 4)] {
        let path = dir.join(name);
        let mut writer = hound::WavWriter::create(path, spec)?;
        for _ in 0..count {
            for clip in &clips {
                for sample in hound::WavReader::open(clip)?.samples::<i16>() {
                    writer.write_sample(sample?)?;
                }
                for _ in 0..25_600 {
                    writer.write_sample(0i16)?;
                }
            }
        }
        writer.finalize()?;
    }
    Ok(())
}

#[test]
#[ignore = "End-to-end local benchmark, requires installed models and fixtures or YINGZI_BENCH_MEDIA"]
fn local_benchmark() -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::time::Instant;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let zh = root.join("tests/fixtures/chinese.wav");
    let ja = root.join("tests/fixtures/japanese-test.mp4");
    let repeat = tmp.path().join("repeat.wav");
    let mix = tmp.path().join("mix.wav");
    let media = std::env::var_os("YINGZI_BENCH_MEDIA").map(std::path::PathBuf::from);
    let engine = crate::inference::Engine::default();
    let jobs = std::env::var("YINGZI_BENCH")
        .unwrap_or_else(|_| "short repeat mix short repeat mix".into());
    if jobs
        .split_whitespace()
        .any(|s| matches!(s, "repeat" | "mix"))
    {
        prepare_benchmark_audio(root, tmp.path(), &zh)?;
    }
    for name in jobs.split_whitespace() {
        let (path, language, expected) = match name {
            "short" => (&zh, "Chinese", Some(1)),
            "ja" => (&ja, "Japanese", None),
            "repeat" => (&repeat, "Chinese", Some(12)),
            "mix" => (&mix, "", Some(8)),
            "media" => (
                media.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Set YINGZI_BENCH_MEDIA to a local audio or video file")
                })?,
                "",
                None,
            ),
            _ => anyhow::bail!("Unknown audio sample {name}"),
        };
        let dir = tempfile::tempdir_in(tmp.path())?;
        let mut doc = Doc::create(
            dir.path(),
            path,
            json!({
                "track":0, "device":"auto", "recognition_backend":"local", "language":language,
                "bilingual":false, "segmentation_mode":"smart", "context":""
            }),
        )?;
        // Match Studio::launch: distinct cancellation flags, shared worker.
        let mut r = Runner::new(root, Arc::new(|_, _| {}))?;
        r.engine = engine.clone();
        let t = Instant::now();
        r.generate(&mut doc, false, false)?;
        let seconds = t.elapsed().as_secs_f64();
        validate(&doc.cues)?;
        let state = read_json(&doc.cache().join("state.json"))?;
        if let Some(out) = std::env::var_os("YINGZI_BENCH_DUMP") {
            let folder = std::path::PathBuf::from(out);
            fs::create_dir_all(&folder)?;
            fs::write(
                folder.join(format!("{name}.json")),
                serde_json::to_vec(&state)?,
            )?;
            fs::copy(
                doc.work().join("original.srt"),
                folder.join(format!("{name}.srt")),
            )?;
        }
        let spans = state["spans"].as_array().unwrap().len();
        if let Some(count) = expected {
            assert_eq!(spans, count);
        }
        let sha = |buf: &[u8]| format!("{:x}", Sha256::digest(buf));
        let srt = fs::read(doc.work().join("original.srt"))?;
        println!(
            "{}",
            json!({
                "tag":name, "seconds":seconds, "duration":state["duration"], "spans":spans,
                "rows":doc.cues.len(), "srt":sha(&srt),
                "records":sha(&serde_json::to_vec(&state["records"])?),
                "words":sha(&serde_json::to_vec(&state["alignments"])?)
            })
        );
    }
    engine.release();
    assert!(!engine.resident());
    Ok(())
}

#[test]
fn project_import_dedup_and_full_history() -> Result<()> {
    use crate::studio::Studio;
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("外部");
    let target = tmp.path().join("本机");
    let mut d = Doc::create(
        &source,
        Path::new(""),
        json!({"language":"Japanese","future":true}),
    )?;
    d.cues = vec![
        Cue::new(0., 1., "あい", "Japanese"),
        Cue::new(1., 2., "あ世界", "Japanese"),
    ];
    d.editor =
        json!({"step":2,"selected_rows":[0,1,8],"search":"あ","last_export_target":"demo.srt"});
    d.extra.insert("preserve".into(), json!(123));
    d.save()?;
    fs::create_dir_all(d.work())?;
    fs::write(d.work().join("original.srt"), "original")?;
    let mut s = Studio::new(target.clone());
    s.import(&d.path)?;
    let first = s.doc.as_ref().unwrap().clone();
    assert_eq!(s.selected.len(), 2);
    s.query = "世界".into();
    s.refilter();
    assert_eq!(s.rows(), vec![1]);
    s.query = "あ".into();
    s.refilter();
    s.select(0, false, false, false);
    s.select(1, true, false, false);
    assert_eq!(s.tab, 2);
    assert_eq!(s.last_output, Some("demo.srt".into()));
    assert_eq!(first.extra["preserve"], 123);
    assert_eq!(
        fs::read_to_string(first.work().join("original.srt"))?,
        "original"
    );
    first.snapshot("初始版本")?;
    let snapshot = first.versions()[0].clone();
    s.opts["language"] = json!("English");
    s.query.clear();
    s.edited();
    s.flush()?;
    s.import(&d.path)?;
    assert_eq!(s.opts["language"], "English");
    assert_eq!(library(&target, false).len(), 1);
    assert!(s.compare_history(&d.path).is_err());
    s.compare_history(&snapshot)?;
    s.restore_history()?;
    assert_eq!(s.opts["language"], "Japanese");
    assert_eq!(s.query, "あ");
    assert_eq!(s.selected.len(), 2);
    assert!(first.versions().len() >= 2);
    s.select(0, false, false, false);
    s.begin_split()?;
    s.split_at = 0.45;
    s.split_pos = 1;
    s.split()?;
    assert_eq!(s.cues()[0].end, 0.45);
    assert_eq!(s.cues()[1].text, "い");
    s.undo(false);
    s.flush()?;
    assert_eq!(s.cues(), &d.cues);
    assert_eq!(Doc::load(&d.path)?.cues, d.cues);
    Ok(())
}
#[test]
fn subtitle_markup_and_boundaries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path().join("in.srt");
    let a = "1\r00:00:00,000 --> 00:00:01,000\r<b>X&amp;Y</b><br />&#x4E2D;";
    fs::write(&p, a)?;
    assert_eq!(formats::read_srt(&p)?.0[0].text, "X&Y\n中");
    // Overlaps, blanks, order and simultaneous lines are fixed and reported.
    fs::write(
        &p,
        "1\n00:00:04,000 --> 00:00:06,000\nC\n\n2\n00:00:00,000 --> 00:00:03,000\nA\n\n\
         3\n00:00:02,000 --> 00:00:04,000\nB\n\n4\n00:00:02,000 --> 00:00:03,500\nB2\n\n\
         5\n00:00:07,000 --> 00:00:08,000\n<i></i>\n\n6\n00:00:09,000 --> 00:00:09,000\nD",
    )?;
    let (cues, notes) = formats::read_srt(&p)?;
    let rows: Vec<_> = cues
        .iter()
        .map(|c| (ms(c.start), ms(c.end), c.text.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (0, 2000, "A"),
            (2000, 4000, "B\nB2"),
            (4000, 6000, "C"),
            (9000, 10000, "D")
        ]
    );
    assert_eq!(notes.len(), 5);
    for bad in [
        format!("{a}\r00:00:01,200 --> 00:00:01,300\rA"),
        format!("{a}\0"),
    ] {
        fs::write(&p, bad)?;
        assert!(formats::read_srt(&p).is_err());
    }
    Ok(())
}
#[test]
fn mp4_track_selection_and_cropped_ass() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("双音轨.mkv");
    let stop = stop_flag();
    execute(
        ff(root)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=640x360:r=24:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "1:a",
                "-c:v",
                "libx264",
                "-c:a:0",
                "aac",
                "-c:a:1",
                "pcm_s16le",
            ])
            .arg(&src),
        &stop,
    )?;
    let mut d = Doc::create(
        tmp.path(),
        &src,
        json!({"video_export":{"audio_track":"all","audio_mode":"auto","rate_mode":"bitrate","video_bitrate":900,"sample_rate":48000,"channels":2,"encoder":"cpu","crop_subtitles":true},"subtitle_style":{"background_opacity":60,"radius":4,"padding":6,"line_spacing":7}}),
    )?;
    d.cues = vec![Cue::new(0., 2., "字幕", "Chinese")];
    let info = probe(root, &src)?;
    assert_eq!(
        info.plan(&d.options["video_export"], 0)?.tracks,
        vec![(0, true), (1, false)]
    );
    assert!(info.plan(&json!({"audio_mode":"copy"}), 0).is_err());
    assert!(info.plan(&json!({"audio_track":2}), 0).is_err());
    assert_eq!(
        info.plan(&json!({"audio_track":1,"audio_mode":"aac"}), 0)?
            .tracks,
        vec![(1, false)]
    );
    assert!(formats::can_crop(&d.cues, &d.options));
    let frame = caption_frame(
        root,
        &formats::burn_script(&d.cues, "original", &d.options, false)?,
    )?;
    assert_eq!(frame.pixels[0].a(), 0);
    assert!(frame
        .pixels
        .iter()
        .any(|pixel| pixel.a() > 200 && pixel.r() > 100));
    let target = tmp.path().join("测试.mp4");
    let e = Export {
        clip: false,
        target: target.clone(),
        start: 0.,
        end: 2.,
        mode: "original".into(),
        burn: true,
        sidecar: false,
        track: 0,
    };
    encode(root, &d, &src, &e, &stop, &|_, _| {})?;
    let out = probe(root, &target)?;
    assert_eq!(
        out.audio.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(),
        ["aac", "aac"]
    );
    let details = ff(root).arg("-i").arg(&target).output()?;
    let log = String::from_utf8_lossy(&details.stderr);
    assert!(log.contains("48000 Hz, stereo") && log.contains("44100 Hz, mono"));
    let pixels = ff(root)
        .arg("-i")
        .arg(&target)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()?;
    assert!(
        pixels
            .stdout
            .as_chunks::<3>()
            .0
            .iter()
            .skip(640 * 180)
            .any(|p| p[0] > 150 && p[1] > 150),
        "字幕未烧录"
    );
    Ok(())
}

#[test]
fn api_language_and_preflight() -> Result<()> {
    use crate::api::*;
    assert_eq!(
        speech_result(
            &json!({"text":" 我 \n 国  ABC  ","languages":[{"code":"ja"}]}),
            ""
        )?,
        ("我国 ABC".into(), "Japanese".into())
    );
    assert_eq!(
        speech_result(&json!({"text":"Hello","languages":["zh-cn"]}), "")?.1,
        "English"
    );
    let tmp = tempfile::tempdir()?;
    let mut p = Doc::create(
        tmp.path(),
        &silent_wav(tmp.path())?,
        json!({"recognition_backend":"online","translation_backend":"online","bilingual":true,"language":"English"}),
    )?;
    let runner = Runner::new(tmp.path(), Arc::new(|_, _| {}))?;
    assert!(runner
        .generate(&mut p, false, false)
        .unwrap_err()
        .to_string()
        .contains("翻译接口"));
    assert_eq!(runner.usage.lock().unwrap().calls, 0);
    Ok(())
}

#[test]
#[ignore = "Round-trip real library projects and versions in a temporary directory"]
fn legacy_roundtrip() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    let mut count = 0;
    let mut versions = 0;
    let mut n = 0;
    for path in library(root, false) {
        let original = fs::read(&path)?;
        let d = Doc::load(&path)?;
        count += 1;
        n += d.cues.len();
        for old in d.versions() {
            d.history_entry(&old)?;
            versions += 1;
        }
        let clone = tmp.path().join(format!("{count}.yingziproj"));
        atomic(&clone, &d.encoded()?)?;
        let reopened = Doc::load(&clone)?;
        assert_eq!(d.cues, reopened.cues);
        assert_eq!(d.options, reopened.options);
        assert_eq!(d.video, reopened.video);
        assert_eq!(original, fs::read(&path)?);
    }
    println!("{count} active projects, {n} cues, {versions} snapshots");
    Ok(())
}

/// Loopback transcription service. Replies after `delay` with the status and
/// text chosen from the uploaded WAV. Runs until the test process exits.
fn mock_speech(
    delay: std::time::Duration,
    reply: impl Fn(&[u8]) -> (u16, String) + Send + Sync + 'static,
) -> Result<serde_json::Value> {
    use crate::api::*;
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let reply = Arc::new(reply);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let reply = reply.clone();
            std::thread::spawn(move || -> Result<()> {
                let mut r = BufReader::new(&stream);
                let (mut line, mut len) = (String::new(), 0);
                while r.read_line(&mut line)? > 0 && line != "\r\n" {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse()?;
                    }
                    line.clear();
                }
                let mut data = vec![0; len];
                r.read_exact(&mut data)?;
                let start = data.windows(4).position(|b| b == b"RIFF").unwrap();
                let size = u32::from_le_bytes(data[start + 4..start + 8].try_into()?) as usize;
                let (status, text) = reply(&data[start..start + 8 + size]);
                std::thread::sleep(delay);
                let body = json!({"text":text}).to_string();
                write!(stream,"HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len())?;
                Ok(())
            });
        }
    });
    let mut v = json!({LLM:{}});
    v[ASR] = json!({"base_url":base,"model":"unit","timeout":30,"concurrency":4});
    prepared(&v, &["local-test-secret".into(), String::new()])
}

#[test]
#[ignore = "Requires local models and fixtures, uses a loopback transcription service"]
fn online_alignment_overlaps_and_resumes() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir()?;
    prepare_benchmark_audio(root, tmp.path(), &root.join("tests/fixtures/chinese.wav"))?;
    let mut run = Runner::new(root, Arc::new(|_, _| {}))?;
    let project = |backend: &str| {
        Doc::create(
            tmp.path(),
            &tmp.path().join("repeat.wav"),
            json!({"track":0,"device":"auto","recognition_backend":backend,"language":"Chinese","bilingual":false}),
        )
    };
    let state = |d: &Doc| -> Result<State> {
        Ok(serde_json::from_value(read_json(
            &d.cache().join("state.json"),
        )?)?)
    };
    let mut local = project("local")?;
    run.generate(&mut local, false, false)?;
    let expected = state(&local)?;
    let line = expected.records[0].as_ref().unwrap().text.clone();
    assert_eq!(expected.records.len(), 12);

    // One segment is rejected, then the account is refused before it is retried.
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    run.config = mock_speech(std::time::Duration::from_millis(150), move |_| {
        match count.fetch_add(1, Ordering::Relaxed) + 1 {
            7 => (400, String::new()),
            10 => (401, String::new()),
            _ => (200, line.clone()),
        }
    })?;
    let mut online = project("online")?;
    assert!(run
        .generate(&mut online, false, false)
        .unwrap_err()
        .is::<crate::api::Global>());
    let partial = state(&online)?;
    let missing = partial.records.iter().filter(|r| r.is_none()).count();
    assert!((2..=6).contains(&missing));
    // Finished rows were aligned during recognition and survive the failure.
    assert!(partial.alignments[..4].iter().all(Option::is_some));

    let before = calls.load(Ordering::Relaxed);
    run.generate(&mut online, true, false)?;
    assert_eq!(calls.load(Ordering::Relaxed) - before, missing);
    let done = state(&online)?;
    assert_eq!(json!(done.records), json!(expected.records));
    assert_eq!(json!(done.alignments), json!(expected.alignments));
    assert_eq!(online.cues, local.cues);
    Ok(())
}
