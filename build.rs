use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=player.rc");
    println!("cargo:rerun-if-changed=assets/HEVCPlayer.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Help and Windows Explorer must describe the same running binary.
    let package = env!("CARGO_PKG_VERSION");
    let (base, revision) = package.split_once("-beta.").unwrap_or((package, "0"));
    let display = if revision == "0" {
        base.strip_suffix(".0").unwrap_or(base).to_owned()
    } else {
        format!("{base}b{revision}")
    };
    println!("cargo:rustc-env=HEVC_DISPLAY_VERSION={display}");
    let numeric = format!("{base}.{revision}");
    let resource = out.join("player.rc");
    let contents = include_str!("player.rc")
        .replace("@VERSION_TUPLE@", &numeric.replace('.', ","))
        .replace("@FILE_VERSION@", &numeric)
        .replace("@PRODUCT_VERSION@", &display);
    fs::write(&resource, contents).expect("write player version resource");
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let file = out.join(if msvc { "player.res" } else { "player.o" });
    let mut cmd = Command::new(if msvc { "rc.exe" } else { "windres.exe" });
    if msvc {
        cmd.arg("/nologo").arg("/fo").arg(&file).arg(&resource);
    } else {
        cmd.args(["--codepage=65001", "-i"])
            .arg(&resource)
            .args(["-O", "coff", "-o"])
            .arg(&file);
    }
    match cmd.status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", file.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!(
            "cargo:warning=Windows resource compiler unavailable; using default executable icon"
        ),
        other => panic!("Windows resource compilation failed: {other:?}"),
    }
}
