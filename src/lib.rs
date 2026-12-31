//! Shared project, subtitle and inference services for the desktop and MCP binaries.
pub mod api;
pub mod assets;
pub mod doc;
pub mod formats;
pub mod inference;
pub mod maintenance;
pub mod media;
pub mod pipeline;
pub mod timeline;

use anyhow::{Context, Result};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

pub fn root() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let parent = exe.parent().context("无法定位映字目录")?;
    if let Some(target) = parent.parent().filter(|p| p.ends_with("target")) {
        return Ok(target.parent().context("无法定位源码目录")?.into());
    }
    Ok(parent.into())
}

fn open_lock(root: &Path, name: &str) -> Result<File> {
    fs::create_dir_all(root.join("projects"))?;
    Ok(File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("projects").join(name))?)
}

/// Only another desktop instance can service the GUI's .open inbox.
/// Keep the original lock for compatibility with older installations.
pub fn desktop_lock(root: &Path) -> Result<Option<File>> {
    let lock = open_lock(root, ".rust.lock")?;
    match fs2::FileExt::try_lock_exclusive(&lock) {
        Ok(()) => Ok(Some(lock)),
        Err(e) if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            let marker = open_lock(root, ".mcp.lock")?;
            fs2::FileExt::try_lock_shared(&marker)
                .context("MCP 正在处理工程，请等任务结束后再打开映字")?;
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

/// Held for a single mutation, never for an idle MCP connection.
pub fn mcp_write_lock(root: &Path) -> Result<(File, File)> {
    let marker = open_lock(root, ".mcp.lock")?;
    fs2::FileExt::try_lock_exclusive(&marker).context("另一项 MCP 任务正在写入工程")?;
    let lock = open_lock(root, ".rust.lock")?;
    fs2::FileExt::try_lock_exclusive(&lock).context("请先关闭映字桌面版再写入工程")?;
    Ok((lock, marker))
}
