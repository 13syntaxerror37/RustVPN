//! Self-update for the Windows installer: finds MustelaVPN-<version>-windows-x64.exe
//! on the latest release, downloads it to the user's temp folder with the
//! system curl, and checks it against the SHA-256 digest GitHub publishes
//! for each release asset. The desktop app then runs it.
use crate::json::{self, Json};
use crate::{checked, kill_switch, Runner};
use std::path::PathBuf;

const PREFIX: &str = "MustelaVPN-";
const SUFFIX: &str = "-windows-x64.exe";
/// Generous for the installer; refuses anything far larger.
const MAX_BYTES: &str = "400000000";

#[derive(Debug, PartialEq)]
pub(crate) struct Installer { pub(crate) name: String, pub(crate) url: String, pub(crate) sha256: String }

/// The release's Windows installer, if its name, download address and digest
/// all have the expected form for `repo`.
pub(crate) fn installer(release: &Json, repo: &str) -> Option<Installer> {
    let tag = release.get("tag_name")?.text()?;
    if tag.len() > 30 || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') { return None; }
    release.get("assets")?.array()?.iter().find_map(|asset| {
        let name = asset.get("name")?.text()?;
        if !name.starts_with(PREFIX) || !name.ends_with(SUFFIX) || name.len() > 80 ||
            !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { return None; }
        let url = asset.get("browser_download_url")?.text()?;
        if url != format!("https://github.com/{repo}/releases/download/{tag}/{name}") { return None; }
        let sha256 = asset.get("digest")?.text()?.strip_prefix("sha256:")?.to_ascii_lowercase();
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        Some(Installer { name: name.into(), url: url.into(), sha256 })
    })
}

fn repository() -> &'static str { option_env!("MUSTELA_RELEASE_REPOSITORY").unwrap_or("UnLovedCookie/MustelaVPN") }

/// Downloads the installer of release `tag` and returns its path once its
/// digest matches.
pub(crate) fn download<R: Runner>(r: &R, tag: &str) -> Result<PathBuf, String> {
    if kill_switch::offline_armed() {
        return Err("Turn off the kill switch, or connect, to download the update.".into());
    }
    let url = kill_switch::control_url("release-mustela").ok_or("Unknown release address")?;
    let text = checked(r, "curl", &["--disable", "--fail", "--silent", "--show-error", "--proto", "=https",
        "--ssl-no-revoke", "--user-agent", "Mustela VPN", "--max-time", "15", "--max-filesize", "1048576", url], 16)?;
    let release = json::parse(&text)?;
    if release.get("tag_name").and_then(Json::text) != Some(tag) {
        return Err("The latest release changed; check for updates again.".into());
    }
    let found = installer(&release, repository()).ok_or("This release has no Windows installer yet.")?;
    let dir = std::env::temp_dir().join("MustelaVPN-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not prepare the download folder: {e}"))?;
    let path = dir.join(&found.name);
    let target = path.to_str().ok_or("Unsupported temp folder path")?;
    checked(r, "curl", &["--disable", "--fail", "--silent", "--show-error", "--location", "--proto", "=https",
        "--proto-redir", "=https", "--ssl-no-revoke", "--user-agent", "Mustela VPN", "--max-time", "900",
        "--max-filesize", MAX_BYTES, "--output", target, &found.url], 905)
        .map_err(|e| format!("Download failed: {e}"))?;
    let actual = sha256_file(&path)?;
    if actual != found.sha256 {
        let _ = std::fs::remove_file(&path);
        return Err("The downloaded installer did not match the release checksum, so it was deleted.".into());
    }
    Ok(path)
}

fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    use windows_sys::Win32::Security::Cryptography::{BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
        BCryptHashData, BCRYPT_SHA256_ALG_HANDLE};
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = std::ptr::null_mut();
    if unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) } != 0 {
        return Err("SHA-256 is unavailable".into());
    }
    struct Hash(*mut core::ffi::c_void);
    impl Drop for Hash { fn drop(&mut self) { unsafe { BCryptDestroyHash(self.0) }; } }
    let hash = Hash(hash);
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 { break; }
        if unsafe { BCryptHashData(hash.0, buffer.as_ptr(), read as u32, 0) } != 0 { return Err("Hashing failed".into()); }
    }
    let mut digest = [0u8; 32];
    if unsafe { BCryptFinishHash(hash.0, digest.as_mut_ptr(), 32, 0) } != 0 { return Err("Hashing failed".into()); }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(name: &str, url: &str, digest: &str) -> Json {
        json::parse(&format!(r#"{{"tag_name":"v0.9.9","assets":[{{"name":"notes.txt"}},
            {{"name":"{name}","browser_download_url":"{url}","digest":"{digest}"}}]}}"#)).unwrap()
    }
    const SUM: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789ABCDEF";
    #[test] fn finds_the_installer_of_this_repository_only() {
        let good = "https://github.com/o/r/releases/download/v0.9.9/MustelaVPN-0.9.9-windows-x64.exe";
        let found = installer(&release("MustelaVPN-0.9.9-windows-x64.exe", good, SUM), "o/r").unwrap();
        assert_eq!(found.url, good);
        assert_eq!(found.sha256, SUM[7..].to_ascii_lowercase());
        assert!(installer(&release("MustelaVPN-0.9.9-windows-x64.exe", good, SUM), "evil/r").is_none());
        assert!(installer(&release("MustelaVPN-0.9.9-windows-x64.exe", good, "sha1:00"), "o/r").is_none());
        assert!(installer(&release("Other-0.9.9-windows-x64.exe",
            "https://github.com/o/r/releases/download/v0.9.9/Other-0.9.9-windows-x64.exe", SUM), "o/r").is_none());
    }
    #[test] fn hashes_files_with_sha256() {
        let path = std::env::temp_dir().join(format!("mustela-sha-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(sha256_file(&path).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(path);
    }
}
