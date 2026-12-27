//! One local inference session per application. Each request gets its own cancellation flag.
use crate::media::{check, cmd, Process, Stop};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(180);

const WORKER: &str = "runtime-native/inference/yingzi-infer.exe";
const RUNTIME: &[&str] = &[
    "yingzi_torch.dll",
    "torch_cpu.dll",
    "c10.dll",
    "onnxruntime.dll",
    "silero_vad.onnx",
];

pub fn ready(root: &Path) -> bool {
    root.join(WORKER).is_file()
        && RUNTIME
            .iter()
            .all(|file| root.join("runtime-native/inference").join(file).is_file())
}

pub fn ensure_ready(root: &Path) -> Result<()> {
    ensure!(
        ready(root),
        "原生推理组件不完整，请重新解压映字或从源码构建"
    );
    Ok(())
}

#[derive(Default, Clone)]
pub struct Engine(Arc<Mutex<Option<Worker>>>);

struct Worker {
    root: PathBuf,
    process: Process,
    lines: mpsc::Receiver<String>,
    last: Instant,
}

impl Engine {
    /// Never wait on a running inference request from the UI thread.
    pub fn resident(&self) -> bool {
        let Ok(mut slot) = self.0.try_lock() else {
            return true;
        };
        if let Some(w) = slot.as_mut() {
            if w.last.elapsed() < IDLE && w.process.0.try_wait().is_ok_and(|v| v.is_none()) {
                return true;
            }
            slot.take();
        }
        false
    }

    pub fn release(&self) {
        if let Ok(mut slot) = self.0.try_lock() {
            slot.take();
        }
    }

    pub fn infer(
        &self,
        root: &Path,
        stop: &Stop,
        kind: &str,
        device: &str,
        mut req: Value,
    ) -> Result<Value> {
        check(stop)?;
        let mut slot = self.0.lock().map_err(|_| anyhow!("推理进程锁定失败"))?;
        check(stop)?;
        // Only put the worker back after reading a complete response. Cancellation,
        // broken pipes and invalid JSON must not leak a stale response to another job.
        let mut worker = match slot.take() {
            Some(mut w) if w.root == root && w.last.elapsed() < IDLE => {
                if w.process.0.try_wait()?.is_none() {
                    w
                } else {
                    Worker::start(root)?
                }
            }
            _ => Worker::start(root)?,
        };
        req["kind"] = kind.into();
        req["device"] = device.into();
        let mut reply = worker.call(stop, req)?;
        if std::env::var_os("YINGZI_METRICS").is_some() {
            eprintln!("inference {kind} {}", reply["stats"]);
        }
        ensure!(
            reply.get("data").is_some() || reply["error"].is_string(),
            "推理结果不完整"
        );
        worker.last = Instant::now();
        *slot = Some(worker);
        if let Some(msg) = reply["error"].as_str() {
            bail!("{msg}")
        }
        Ok(reply["data"].take())
    }
}

impl Worker {
    fn start(root: &Path) -> Result<Self> {
        ensure_ready(root)?;
        let mut process = Process(
            cmd(root.join(WORKER))
                .current_dir(root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let stdout = process.0.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            root: root.into(),
            process,
            lines,
            last: Instant::now(),
        })
    }

    fn call(&mut self, stop: &Stop, req: Value) -> Result<Value> {
        let pipe = self.process.0.stdin.as_mut().unwrap();
        if writeln!(pipe, "{req}").and_then(|_| pipe.flush()).is_err() {
            return Err(self.exited());
        }
        loop {
            check(stop)?;
            match self.lines.recv_timeout(Duration::from_millis(75)) {
                Ok(line) => return serde_json::from_str(&line).context("推理回包无效"),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(_) => return Err(self.exited()),
            }
        }
    }

    /// The pipes close slightly before the exit code becomes available.
    fn exited(&mut self) -> anyhow::Error {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match self.process.0.try_wait() {
                Ok(Some(status)) => return anyhow!("{}", describe_exit(status.code())),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => return anyhow!("推理进程没有响应，请重试"),
            }
        }
    }
}

fn describe_exit(code: Option<i32>) -> String {
    let code = code.unwrap_or(-1) as u32;
    let hint = match code {
        0xC000_0135 | 0xC000_0139 => {
            "缺少运行库，请安装或修复 Microsoft Visual C++ x64 运行库，再检查推理组件"
        }
        0xC000_0017 | 0xC000_012D => "系统内存不足，请关闭其他程序或增大虚拟内存",
        0xC000_0005 | 0xC000_0409 => "进程崩溃，请更新显卡驱动，或把运行设备改为 CPU 后重试",
        _ => "请检查可用内存和推理组件",
    };
    format!("推理进程已退出，代码 0x{code:08X}。{hint}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::stop_flag;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    #[test]
    fn missing_components_fail_before_spawn() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let exe = root.join(WORKER);
        std::fs::create_dir_all(exe.parent().unwrap())?;
        std::fs::write(&exe, [])?;
        for file in RUNTIME {
            assert!(ensure_ready(root).is_err());
            std::fs::write(exe.with_file_name(file), [])?;
        }
        ensure_ready(root)
    }

    #[test]
    #[cfg(windows)]
    fn crash_reports_the_exit_code() -> Result<()> {
        let mut process = Process(
            cmd("cmd.exe")
                .args(["/c", "exit -1073741515"])
                .stdin(Stdio::piped())
                .spawn()?,
        );
        while process.0.try_wait()?.is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        let (_, lines) = mpsc::channel();
        let mut worker = Worker {
            root: PathBuf::new(),
            process,
            lines,
            last: Instant::now(),
        };
        let err = worker.call(&stop_flag(), json!({})).unwrap_err();
        assert!(err.to_string().contains("0xC0000135"));
        assert!(err.to_string().contains("Visual C++"));
        Ok(())
    }

    #[test]
    fn cancelled_request_never_starts_a_worker() {
        let engine = Engine::default();
        let stop = stop_flag();
        stop.store(true, Ordering::Relaxed);
        let err = engine
            .infer(Path::new("."), &stop, "warm", "cpu", json!({}))
            .unwrap_err();
        assert!(err.to_string().contains("已取消"));
        assert!(!engine.resident());
    }

    #[test]
    #[ignore = "Requires the native runtime and Silero VAD"]
    fn cancel_restart_and_expire() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let engine = Engine::default();
        let stop = stop_flag();
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(10));
                stop.store(true, Ordering::Relaxed);
            });
            engine.infer(root, &stop, "warm", "cpu", json!({}))
        });
        assert!(result.unwrap_err().to_string().contains("已取消"));
        assert!(!engine.resident());
        let warm = || engine.infer(root, &stop_flag(), "warm", "cpu", json!({}));
        assert_eq!(warm()?, true);
        let id = || engine.0.lock().unwrap().as_ref().unwrap().process.0.id();
        let first = id();
        warm()?;
        assert_eq!(first, id());
        // Simulate abrupt worker loss and a subsequent idle timeout without sleeping.
        engine
            .0
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .process
            .0
            .kill()?;
        engine
            .0
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .process
            .0
            .wait()?;
        warm()?;
        assert_ne!(first, id());
        engine.0.lock().unwrap().as_mut().unwrap().last -= IDLE;
        assert!(!engine.resident());
        Ok(())
    }
}
