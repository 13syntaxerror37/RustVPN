//! All application-owned files are written under the current user's directories.
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

extern "C" { fn geteuid() -> u32; fn flock(fd: i32, operation: i32) -> i32; }
pub fn uid() -> u32 { unsafe { geteuid() } }
fn home() -> Result<PathBuf, String> {
    let p = std::env::var_os("HOME").map(PathBuf::from).ok_or("HOME is not set")?;
    if !p.is_absolute() { return Err("HOME must be an absolute path".into()); }
    Ok(p)
}
fn base(variable: &str, fallback: &str) -> Result<PathBuf, String> {
    match std::env::var_os(variable).filter(|v| !v.is_empty()) {
        Some(v) => {
            let p = PathBuf::from(v);
            if !p.is_absolute() { return Err(format!("{variable} must be absolute")); }
            Ok(p)
        }
        None => Ok(home()?.join(fallback)),
    }
}
pub fn data_dir() -> Result<PathBuf, String> {
    Ok(base("XDG_DATA_HOME", ".local/share")?.join("mustela"))
}
pub fn private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.uid() != uid() { return Err(format!("Unsafe user directory: {}", path.display())); }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())
}
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid application path")?;
    private_dir(parent)?;
    write_private_file(path, bytes)
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid application path")?;
    let metadata = fs::symlink_metadata(parent).map_err(|error| error.to_string())?;
    if !metadata.is_dir() || metadata.uid() != uid() || metadata.mode() & 0o022 != 0 {
        return Err(format!("Unsafe parent directory: {}", parent.display()));
    }
    let temporary = parent.join(format!(".mustela-{}-{}.tmp",
        std::process::id(), path.file_name().ok_or("Invalid filename")?.to_string_lossy()));
    let result = (|| {
        let mut file = OpenOptions::new().create_new(true).write(true).mode(0o600)
            .open(&temporary).map_err(|e| e.to_string())?;
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(temporary);
    result
}
pub fn lock() -> Result<File, String> {
    let directory = data_dir()?; private_dir(&directory)?;
    let file = OpenOptions::new().create(true).read(true).write(true).mode(0o600).custom_flags(0x20000)
        .open(directory.join("control.lock")).map_err(|e| e.to_string())?;
    if unsafe { flock(file.as_raw_fd(), 2 | 4) } != 0 { return Err("Another app operation is in progress.".into()); }
    Ok(file)
}
