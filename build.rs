use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=docs/yingzi.ico");
    println!("cargo:rerun-if-changed=tools/yingzi.rc");
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-gnu") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("yingzi-icon.o");
    match Command::new("windres")
        .args(["tools/yingzi.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
    {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bin=yingzi={}", out.display()),
        _ => println!("cargo:warning=windres unavailable, using the in-app icon only"),
    }
}
