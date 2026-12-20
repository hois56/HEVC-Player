//! Per-user installation only. Network and file verification stay off the UI thread.
use crate::window::wide;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    thread,
    time::Duration,
};
use windows_sys::Win32::{Networking::WinHttp::*, System::Registry::*};

const REPO: &str = "hois56/HEVC-Player";
const INTERVAL: Duration = Duration::from_secs(6 * 3600);
const MAX_SETUP: u64 = 512 * 1024 * 1024;

fn installed_at(base: &Path) -> bool {
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\HEVCPlayer").as_ptr(),
            wide("InstallLocation").as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    rc == 0
        && bytes >= 2
        && Path::new(&String::from_utf16_lossy(&buf[..bytes as usize / 2 - 1])) == base
        && base.join("Uninstall.exe").is_file()
}

fn version(s: &str) -> Option<[u16; 3]> {
    let mut parts = s.split('.');
    let parse = |v: &str| {
        if !v.bytes().all(|b| b.is_ascii_digit()) || (v.len() > 1 && v.starts_with('0')) {
            return None;
        }
        v.parse::<u16>().ok()
    };
    let result = [
        parse(parts.next()?)?,
        parse(parts.next()?)?,
        parse(parts.next().unwrap_or("0"))?,
    ];
    parts.next().is_none().then_some(result)
}

// Public releases are stable. The final build supersedes a local beta
// even when their major, minor and patch numbers are identical.
fn newer_stable_release(candidate: &str, current: &str) -> Option<bool> {
    let (base, beta) = match current.split_once("-beta.") {
        Some((base, n)) if n.parse::<u16>().ok()? > 0 => (base, true),
        _ => (current, false),
    };
    let candidate = version(candidate)?;
    let installed = version(base)?;
    Some(candidate > installed || (beta && candidate == installed))
}

struct Release {
    version: String,
    path: String,
    size: u64,
    sha256: String,
}

fn release(json: &Value) -> Option<Release> {
    if json["draft"] != false || json["prerelease"] != false {
        return None;
    }
    let tag = json["tag_name"].as_str()?;
    let number = tag.strip_prefix('v')?;
    version(number)?;
    let name = format!("HEVCPlayer-Setup-{number}-x64.exe");
    let path = format!("/{REPO}/releases/download/{tag}/{name}");
    let asset = json["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == name)?;
    let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    let size = asset["size"].as_u64()?;
    if asset["state"] != "uploaded"
        || asset["browser_download_url"] != format!("https://github.com{path}")
        || !(1..=MAX_SETUP).contains(&size)
        || digest.len() != 64
        || !digest.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some(Release {
        version: number.to_owned(),
        path,
        size,
        sha256: digest.to_ascii_lowercase(),
    })
}

pub struct Ready {
    pub version: String,
    setup: PathBuf,
    // Deny replacement or writes between verification and CreateProcess.
    _verified: File,
}
impl Ready {
    pub fn install_on_exit(self, base: &Path) {
        if installed_at(base) {
            let _ = Command::new(&self.setup)
                .args(["/S", "/UPDATE"])
                .current_dir(base)
                .creation_flags(0x08000000)
                .spawn();
        }
    }
}

fn verify(path: &Path, release: &Release) -> Option<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .ok()?;
    if file.metadata().ok()?.len() != release.size {
        return None;
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).ok()?;
    (format!("{:x}", hash.finalize()) == release.sha256).then_some(file)
}

fn latest() -> Option<Release> {
    let mut bytes = Vec::new();
    download(
        "api.github.com",
        &format!("/repos/{REPO}/releases/latest"),
        &mut bytes,
        1024 * 1024,
    )
    .ok()?;
    release(&serde_json::from_slice(&bytes).ok()?)
}

fn check(
    dir: &Path,
    fetch: impl FnOnce() -> Option<Release>,
    transfer: impl FnOnce(&Release, &mut File) -> io::Result<()>,
) -> Option<Ready> {
    fs::create_dir_all(dir).ok()?;
    let _lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(dir.join("checking.lock"))
        .ok()?;
    let marker = dir.join("current");
    let setup = dir.join("HEVCPlayer-Setup.exe");
    let current = env!("CARGO_PKG_VERSION");
    if fs::read_to_string(&marker).as_deref().ok() == Some(current)
        && fs::metadata(&marker)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()
            .is_some_and(|age| age < INTERVAL)
    {
        return None;
    }
    let release = fetch()?;
    if !newer_stable_release(&release.version, current)? {
        let _ = fs::remove_file(setup);
        let _ = fs::write(marker, current);
        return None;
    }
    let verified = verify(&setup, &release).or_else(|| {
        // A process may close part way through a download. Never execute a
        // partial file or rely on a checksum supplied by the local cache.
        let part = dir.join("incoming.part");
        let _ = fs::remove_file(&part);
        let mut out = File::create_new(&part).ok()?;
        transfer(&release, &mut out).ok()?;
        out.sync_all().ok()?;
        drop(out);
        if verify(&part, &release).is_none() {
            let _ = fs::remove_file(part);
            return None;
        }
        fs::rename(part, &setup).ok()?;
        verify(&setup, &release)
    })?;
    Some(Ready {
        version: release.version,
        setup,
        _verified: verified,
    })
}

pub fn watch(base: PathBuf, profile: PathBuf, notify: impl FnOnce(Ready)) {
    thread::sleep(Duration::from_secs(2));
    if !installed_at(&base) {
        return;
    }
    let dir = profile.join("HEVCPlayer").join("updates");
    loop {
        if let Some(update) = check(&dir, latest, |r, file| {
            download("github.com", &r.path, file, r.size)
        }) {
            notify(update);
            return;
        }
        thread::sleep(INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({"tag_name":"v2.0", "draft":false, "prerelease":false, "assets":[{
            "name":"HEVCPlayer-Setup-2.0-x64.exe", "size":3, "state":"uploaded",
            "browser_download_url":"https://github.com/hois56/HEVC-Player/releases/download/v2.0/HEVCPlayer-Setup-2.0-x64.exe",
            "digest":format!("sha256:{:x}", Sha256::digest(b"abc"))
        }]})
    }
    #[test]
    fn final_release_replaces_beta_without_downgrading() {
        assert_eq!(newer_stable_release("1.1", "1.1.1-beta.1"), Some(false));
        assert_eq!(newer_stable_release("1.1.1", "1.1.1-beta.1"), Some(true));
        assert_eq!(newer_stable_release("1.1.1", "1.1.1"), Some(false));
        assert_eq!(newer_stable_release("1.2", "1.1.1-beta.2"), Some(true));
        assert_eq!(newer_stable_release("1.2b1", "1.1.1-beta.1"), None);
    }
    #[test]
    fn stable_release_from_the_expected_repository_only() {
        assert!(version("1.10") > version("1.9.9"));
        assert_eq!(version("1.1.0"), version("1.1"));
        for s in [
            "", "v1.2", "01.0", "1", "1.2.beta", "1.2.3.4", "1.2-rc", "1.2/..",
        ] {
            assert!(version(s).is_none(), "{s}");
        }
        for key in ["draft", "prerelease"] {
            let mut j = fixture();
            j[key] = json!(true);
            assert!(release(&j).is_none());
        }
        for (key, value) in [
            ("digest", json!(null)),
            ("name", json!("HEVCPlayer.zip")),
            (
                "browser_download_url",
                json!("https://example.com/setup.exe"),
            ),
            ("size", json!(MAX_SETUP + 1)),
            ("state", json!("new")),
        ] {
            let mut j = fixture();
            j["assets"][0][key] = value;
            assert!(release(&j).is_none(), "{key}");
        }
    }
    #[test]
    fn corrupt_incomplete_cached_and_concurrent_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let fetch = || release(&fixture());
        for payload in [b"xxx".as_slice(), b"ab", b"abcd"] {
            assert!(check(path, fetch, |_, f| f.write_all(payload)).is_none());
        }
        let ready = check(path, fetch, |_, f| {
            assert!(check(path, || panic!("concurrent fetch"), |_, _| unreachable!()).is_none());
            f.write_all(b"abc")
        })
        .unwrap();
        assert_eq!(ready.version, "2.0");
        assert!(fs::write(&ready.setup, b"xxx").is_err());
        let cached = check(path, fetch, |_, _| panic!("cached file downloaded again")).unwrap();
        drop(cached);
        let setup = ready.setup.clone();
        drop(ready);
        fs::write(&setup, b"xxx").unwrap();
        assert!(check(path, fetch, |_, _| Err(io::ErrorKind::TimedOut.into())).is_none());
        assert!(
            check(
                path,
                || {
                    let mut r = fetch()?;
                    r.version = "1.0".into();
                    Some(r)
                },
                |_, _| unreachable!()
            )
            .is_none()
        );
        assert!(!setup.exists());
        assert!(check(path, || panic!("rate limit ignored"), |_, _| unreachable!()).is_none());
    }
    #[test]
    #[ignore = "opt-in read-only check against the public release"]
    fn github_release_and_installer_digest() {
        if std::env::var_os("HEVC_VERIFY_RELEASE").is_none() {
            return;
        }
        let r = latest().expect("public release metadata");
        let mut file = tempfile::NamedTempFile::new().unwrap();
        download("github.com", &r.path, &mut file, r.size).unwrap();
        let path = file.into_temp_path();
        assert!(verify(&path, &r).is_some());
        println!("verified {} ({} bytes)", r.version, r.size);
    }
}

// WinHTTP handles TLS validation, system proxy settings and GitHub's HTTPS
// asset redirect. Keep the default prohibition on HTTPS to HTTP redirects.
struct Http(*mut c_void);
impl Http {
    fn new(ptr: *mut c_void) -> io::Result<Self> {
        if ptr.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(ptr))
        }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn download(host: &str, path: &str, out: &mut impl Write, limit: u64) -> io::Result<()> {
    unsafe {
        let session = Http::new(WinHttpOpen(
            wide("HEVCPlayer/Windows").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 5000, 5000, 10000, 20000) == 0 {
            return Err(io::Error::last_os_error());
        }
        let conn = Http::new(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0))?;
        let req = Http::new(WinHttpOpenRequest(
            conn.0,
            null(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let mut status = 0u32;
        let mut len = 4;
        if WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
            || WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut len,
                null_mut(),
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if status != 200 {
            return Err(io::Error::other(format!("HTTP {status}")));
        }
        let mut buf = [0u8; 65536];
        let mut total = 0;
        loop {
            let mut count = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut count) == 0 {
                return Err(io::Error::last_os_error());
            }
            if count == 0 {
                return Ok(());
            }
            total += count as u64;
            if total > limit {
                return Err(io::Error::other("response too large"));
            }
            out.write_all(&buf[..count as usize])?;
        }
    }
}
