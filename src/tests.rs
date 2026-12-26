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
            target: target.clone(),
            start: 0.5,
            end: 2.5,
            mode: "original".into(),
            burn: fmt == "mp4",
            sidecar: true,
            track: 0,
        };
        encode(root, &d, &v, &export, &stop)?;
        let info = probe(root, &target)?;
        assert!((info.duration - 2.).abs() < 0.1);
        let c = formats::read_srt(&target.with_extension("srt"))?;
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
        v[k] = json!({"base_url":base,"model":"unit","timeout":5});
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
