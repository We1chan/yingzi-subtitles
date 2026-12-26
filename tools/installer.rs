#![windows_subsystem = "windows"]
// Build with tools/build-native.ps1 -Package. Only the explicit allowlist is embedded.
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: usize, text: *const u16, title: *const u16, style: u32) -> i32;
}
fn message(body: &str, style: u32) -> i32 {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let text = wide(body);
    let title = wide("映字 · 安装");
    unsafe { MessageBoxW(0, text.as_ptr(), title.as_ptr(), style) }
}
fn windows_tool(path: &str) -> io::Result<Command> {
    let win = env::var_os("SystemRoot").ok_or_else(|| io::Error::other("缺少 Windows 系统目录"))?;
    let mut cmd = Command::new(PathBuf::from(win).join("System32").join(path));
    cmd.creation_flags(0x08000000);
    Ok(cmd)
}
fn unpack(target: &Path) -> io::Result<()> {
    // A CUDA runtime ZIP is several GB. Read the appended archive in a
    // stream so that it never enters a Rust object file or a PE section.
    let mut source = fs::File::open(env::current_exe()?)?;
    let mut footer = [0u8; 16];
    let end = source.seek(SeekFrom::End(-16))?;
    source.read_exact(&mut footer)?;
    let length = u64::from_le_bytes(footer[..8].try_into().unwrap());
    if &footer[8..] != b"YINGZI01" || length == 0 || length >= end {
        return Err(io::Error::other("安装包不完整，请重新下载"));
    }
    source.seek(SeekFrom::Start(end - length))?;
    fs::create_dir_all(target)?;
    let archive = target.join(format!("yingzi-{}.zip", std::process::id()));
    let mut f = fs::File::create_new(&archive)?;
    let extract = (|| {
        if io::copy(&mut source.take(length), &mut f)? != length {
            return Err(io::Error::other("读取安装包失败"));
        }
        f.sync_all()?;
        drop(f);
        let output = windows_tool("tar.exe")?
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(target)
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).to_string(),
            ));
        }
        Ok(())
    })();
    let _ = fs::remove_file(archive);
    extract
}
fn install(test: Option<PathBuf>) -> io::Result<()> {
    if let Some(dir) = test {
        // Do not create shortcuts or touch an existing directory in smoke tests.
        fs::create_dir(&dir)?;
        return unpack(&dir);
    }
    let dir = PathBuf::from(
        env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("无法访问用户目录"))?,
    )
    .join("Programs/Yingzi");
    if message(&format!("安装映字到\n{}\n\n请先关闭本目录下运行的映字。安装将更新程序文件，保留已有工程和设置，并注册当前用户的 .yingziproj 文件关联。\n\n本机生成字幕需另行下载模型。是否继续？",dir.display()),0x24)!=6{return Ok(())}
    unpack(&dir)?;
    let shortcut = windows_tool("WindowsPowerShell/v1.0/powershell.exe")?
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(dir.join("tools/native-shortcut.ps1"))
        .status();
    let registered = windows_tool("WindowsPowerShell/v1.0/powershell.exe")?
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(dir.join("tools/register_project.ps1"))
        .status();
    let notice = if shortcut.is_ok_and(|s| s.success()) && registered.is_ok_and(|s| s.success()) {
        ""
    } else {
        "快捷方式或工程关联未完成，请从安装目录启动。"
    };
    if message(&format!("安装完成。{notice}\n{}\n\n需要本机识别时，请运行 setup-inference.cmd。\n现在启动映字吗？",dir.display()),0x44)==6{
        Command::new(dir.join("yingzi.exe")).current_dir(dir).spawn()?;
    }
    Ok(())
}
fn main() {
    let mut args = env::args_os().skip(1);
    let test = match args.next() {
        None => None,
        Some(a) if a == "--test-install" => Some(
            args.next()
                .map(PathBuf::from)
                .unwrap_or_else(|| std::process::exit(2)),
        ),
        _ => std::process::exit(2),
    };
    if let Err(err) = install(test.clone()) {
        if test.is_none() {
            message(
                &format!("安装失败，请检查磁盘空间、程序占用或文件权限。\n{err}"),
                0x10,
            );
        }
        std::process::exit(1)
    }
}
