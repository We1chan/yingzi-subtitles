//! Verified model downloads shared by the desktop and first-run setup.
use crate::{
    doc::{read_json, write_json},
    media::{check, cmd, Process, Stop},
};
use anyhow::{ensure, Context, Result};
use reqwest::{
    blocking::{Client, RequestBuilder},
    header::{CONTENT_RANGE, RANGE},
    StatusCode,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    thread,
    time::Duration,
};

fn digest(path: &Path, stop: &Stop) -> Result<String> {
    let mut src = File::open(path)?;
    let mut buf = vec![0; 1024 * 1024];
    let mut hash = Sha256::new();
    loop {
        check(stop)?;
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn valid(path: &Path, size: Option<u64>, expected: Option<&str>, stop: &Stop) -> Result<bool> {
    if !path.is_file() || size.is_some_and(|n| path.metadata().map_or(true, |m| m.len() != n)) {
        return Ok(false);
    }
    match expected {
        Some(sha) => Ok(digest(path, stop)? == sha),
        None => Ok(size.is_some()),
    }
}

fn request(client: &Client, url: &str) -> RequestBuilder {
    let mut req = client.get(url);
    if url.starts_with("https://huggingface.co/") {
        if let Ok(token) = std::env::var("HF_TOKEN") {
            req = req.bearer_auth(token);
        }
    }
    req
}

fn download(
    client: &Client,
    url: &str,
    path: &Path,
    size: Option<u64>,
    sha: Option<&str>,
    stop: &Stop,
) -> Result<()> {
    check(stop)?;
    if valid(path, size, sha, stop)? {
        return Ok(());
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = Path::new(&part);
    let mut offset = part.metadata().map_or(0, |m| m.len());
    if size.is_some_and(|n| offset >= n) {
        offset = 0;
    }
    let mut req = request(client, url);
    if offset > 0 {
        req = req.header(RANGE, format!("bytes={offset}-"));
    }
    let mut stream = req.send()?.error_for_status()?;
    if stream.status() == StatusCode::PARTIAL_CONTENT {
        let range = stream
            .headers()
            .get(CONTENT_RANGE)
            .context("下载缺少文件范围")?
            .to_str()?;
        ensure!(
            range.starts_with(&format!("bytes {offset}-")),
            "断点续传位置错误"
        );
    } else {
        offset = 0;
    }
    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .append(offset > 0)
        .truncate(offset == 0)
        .open(part)?;
    let mut buf = vec![0; 1024 * 1024];
    loop {
        check(stop)?;
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
    }
    out.sync_all()?;
    drop(out);
    if !valid(part, size, sha, stop)? {
        // Keep short transfers for resuming. Corrupt complete files must restart.
        if size.is_none_or(|n| part.metadata().is_ok_and(|m| m.len() >= n)) {
            File::create(part)?;
        }
        anyhow::bail!("下载校验失败，请重试");
    }
    fs::rename(part, path)?;
    Ok(())
}

fn file_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !s.starts_with('.')
        && [".json", ".safetensors", ".txt", ".model", ".md"]
            .iter()
            .any(|e| s.ends_with(e))
}

fn model(client: &Client, root: &Path, asset: &str, stop: &Stop) -> Result<()> {
    let models = root.join("models");
    let (repo, dir) = match asset {
        "asr" => ("Qwen/Qwen3-ASR-1.7B", models.join("Qwen3-ASR-1.7B")),
        "align" => (
            "Qwen/Qwen3-ForcedAligner-0.6B",
            models.join("Qwen3-ForcedAligner-0.6B"),
        ),
        "translate" => ("unsloth/Qwen3-4B-Instruct-2507-GGUF", models),
        _ => anyhow::bail!("未知组件"),
    };
    let translate = asset == "translate";
    let gguf = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
    fs::create_dir_all(&dir)?;
    let marker = if translate {
        dir.join(format!("{gguf}.complete"))
    } else {
        dir.join(".complete")
    };
    let api = format!("https://huggingface.co/api/models/{repo}");
    let revision = if marker.is_file() {
        read_json(&marker)?["revision"].clone()
    } else {
        request(client, &api)
            .send()?
            .error_for_status()?
            .json::<Value>()?["sha"]
            .clone()
    };
    let rev = revision.as_str().context("缺少模型版本")?;
    ensure!(
        rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()),
        "模型版本无效"
    );
    let tree = format!("{api}/tree/{rev}?limit=1000");
    let list: Vec<Value> = request(client, &tree).send()?.error_for_status()?.json()?;
    let mut files = Vec::new();
    for item in &list {
        let name = item["path"].as_str().unwrap_or_default();
        if item["type"] != "file"
            || !(if translate {
                name == gguf
            } else {
                file_name(name)
            })
        {
            continue;
        }
        let size = item["size"].as_u64().context("缺少文件大小")?;
        let sha = item["lfs"]["oid"].as_str();
        if name.ends_with(".safetensors") || translate {
            ensure!(sha.is_some(), "缺少模型校验值");
        }
        files.push((name, size, sha));
    }
    ensure!(
        if translate {
            files.len() == 1
        } else {
            ["config.json", "vocab.json", "merges.txt"]
                .iter()
                .all(|key| files.iter().any(|x| &x.0 == key))
                && files.iter().any(|x| x.0.ends_with(".safetensors"))
        },
        "模型文件清单不完整"
    );
    for (name, size, sha) in files {
        let url = format!("https://huggingface.co/{repo}/resolve/{rev}/{name}");
        download(client, &url, &dir.join(name), Some(size), sha, stop)
            .with_context(|| format!("下载 {name} 失败"))?;
    }
    write_json(&marker, &json!({"repo":repo,"revision":rev}))
}

pub fn install(root: &Path, asset: &str, stop: &Stop) -> Result<()> {
    check(stop)?;
    let client = Client::builder()
        .user_agent("Yingzi-Setup/1.0")
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(7200))
        .build()?;
    if asset == "speaker" {
        let path = root.join("models/speaker.onnx");
        let hash = "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b";
        if path.exists() {
            ensure!(
                valid(&path, None, Some(hash), stop)?,
                "已存在其他说话人模型，未覆盖"
            );
            return Ok(());
        }
        fs::create_dir_all(root.join("models"))?;
        return download(&client,"https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",&path,None,Some(hash),stop);
    }
    if asset != "runtime" {
        return model(&client, root, asset, stop);
    }
    let runtime = root.join("runtime");
    let target = runtime.join("llama-cuda");
    fs::create_dir_all(&target)?;
    for (name, hash) in [
        (
            "llama-b10809-bin-win-cuda-12.4-x64.zip",
            "c77bfcd9ed8d91e8721a2d6a290b907fddd4fa5412a47b21c6fa1709116b85f9",
        ),
        (
            "cudart-llama-bin-win-cuda-12.4-x64.zip",
            "8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6",
        ),
    ] {
        let file = runtime.join(name);
        let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/b10809/{name}");
        download(&client, &url, &file, None, Some(hash), stop)?;
        let mut child = Process(
            cmd("tar.exe")
                .arg("-xf")
                .arg(file)
                .arg("-C")
                .arg(&target)
                .spawn()?,
        );
        loop {
            check(stop)?;
            if let Some(code) = child.0.try_wait()? {
                ensure!(code.success(), "解压本机翻译组件失败");
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    write_json(
        &runtime.join("release.json"),
        &json!({"tag":"b10809","backend":"CUDA 12.4"}),
    )
}

fn configured(path: &Path, profile: &str, device: &str) -> Result<Value> {
    ensure!(
        matches!(profile, "original" | "online" | "local") && matches!(device, "cpu" | "cuda"),
        "无效的安装方案或设备"
    );
    let mut data = if path.exists() {
        read_json(path)?
    } else {
        json!({})
    };
    let settings = data.as_object_mut().context("设置文件格式错误，未覆盖")?;
    settings.remove("inference_backend");
    settings.insert("installation_profile".into(), profile.into());
    settings.insert("installation_device".into(), device.into());
    settings.entry("translation_backend").or_insert_with(|| {
        json!(if profile == "online" {
            "online"
        } else {
            "local"
        })
    });
    Ok(data)
}

fn installed(root: &Path, asset: &str) -> bool {
    let model = match asset {
        "asr" => "Qwen3-ASR-1.7B",
        "align" => "Qwen3-ForcedAligner-0.6B",
        "runtime" => {
            return root.join("runtime/llama-cuda/llama-server.exe").is_file()
                && root.join("runtime/release.json").is_file()
        }
        "translate" => {
            return root
                .join("models/Qwen3-4B-Instruct-2507-Q4_K_M.gguf")
                .is_file()
        }
        "speaker" => return root.join("models/speaker.onnx").is_file(),
        _ => return false,
    };
    let dir = root.join("models").join(model);
    let weights: &[&str] = if asset == "asr" {
        &[
            "model-00001-of-00002.safetensors",
            "model-00002-of-00002.safetensors",
        ]
    } else {
        &["model.safetensors"]
    };
    ["config.json", "vocab.json", "merges.txt", ".complete"]
        .iter()
        .chain(weights)
        .all(|f| {
            dir.join(f)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
}

pub fn setup(root: &Path, profile: &str, device: &str) -> Result<()> {
    let path = root.join("settings.json");
    let settings = configured(&path, profile, device)?;
    crate::inference::ensure_ready(root)?;
    let stop = crate::media::stop_flag();
    let mut assets = vec!["asr", "align", "speaker"];
    if profile == "local" {
        assets.extend(["translate", "runtime"]);
    }
    for asset in assets {
        if !installed(root, asset) {
            install(root, asset, &stop).with_context(|| format!("下载 {asset} 失败"))?;
        }
    }
    write_json(&path, &settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_profiles_preserve_preferences() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("settings.json");
        assert_eq!(
            configured(&path, "online", "cpu")?["translation_backend"],
            "online"
        );
        assert_eq!(
            configured(&path, "local", "cuda")?["translation_backend"],
            "local"
        );
        assert!(configured(&path, "unknown", "cuda").is_err());
        let old = json!({"custom":{"keep":true},"translation_backend":"local","inference_backend":"retired","secret":"opaque"});
        write_json(&path, &old)?;
        let next = configured(&path, "online", "cuda")?;
        assert_eq!(
            next,
            json!({"custom":{"keep":true},"translation_backend":"local","secret":"opaque","installation_profile":"online","installation_device":"cuda"})
        );
        assert!(crate::api::settings(tmp.path())?
            .get("inference_backend")
            .is_none());
        fs::write(&path, "{broken")?;
        assert!(setup(tmp.path(), "online", "cpu").is_err());
        assert_eq!(fs::read_to_string(path)?, "{broken");
        Ok(())
    }
    #[test]
    fn resumes_verified_weights_without_exposing_partial_files() -> Result<()> {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
        };
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("weights");
        fs::write(file.with_extension("part"), b"abc")?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/model", listener.local_addr()?);
        let server = thread::spawn(move || -> Result<()> {
            let (mut stream, _) = listener.accept()?;
            let mut request = Vec::new();
            for line in BufReader::new(&stream).lines() {
                let line = line?;
                if line.is_empty() {
                    break;
                }
                request.push(line.to_ascii_lowercase());
            }
            ensure!(request.contains(&"range: bytes=3-".into()));
            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nConnection: close\r\n\r\ndef")?;
            Ok(())
        });
        let sha = format!("{:x}", Sha256::digest(b"abcdef"));
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()?;
        download(
            &client,
            &url,
            &file,
            Some(6),
            Some(&sha),
            &crate::media::stop_flag(),
        )?;
        server.join().unwrap()?;
        assert_eq!(fs::read(&file)?, b"abcdef");
        assert!(!file.with_extension("part").exists());
        Ok(())
    }

    #[test]
    fn snapshot_names_stay_under_model_directory() {
        for s in [
            "config.json",
            "model-00001-of-00002.safetensors",
            "vocab.json",
        ] {
            assert!(file_name(s));
        }
        for s in [
            "../x.json",
            r"..\x.json",
            "C:blob.txt",
            "fake.exe",
            ".complete",
        ] {
            assert!(!file_name(s));
        }
    }
}
