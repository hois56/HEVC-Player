use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=player.rc");
    println!("cargo:rerun-if-changed=assets/HEVCPlayer.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let file = out.join(if msvc { "player.res" } else { "player.o" });
    let mut cmd = Command::new(if msvc { "rc.exe" } else { "windres.exe" });
    if msvc {
        cmd.arg("/nologo").arg("/fo").arg(&file).arg("player.rc");
    } else {
        cmd.args(["--codepage=65001", "-i", "player.rc", "-O", "coff", "-o"]).arg(&file);
    }
    match cmd.status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", file.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!(
            "cargo:warning=Windows resource compiler unavailable; using default executable icon"
        ),
        other => panic!("Windows resource compilation failed: {other:?}"),
    }
}
