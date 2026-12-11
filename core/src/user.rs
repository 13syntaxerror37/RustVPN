//! All application-owned files are written under the current user's directories.
use crate::sys;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(unix)]
fn home() -> Result<PathBuf, String> {
    let p = std::env::var_os("HOME").map(PathBuf::from).ok_or("HOME is not set")?;
    if !p.is_absolute() { return Err("HOME must be an absolute path".into()); }
    Ok(p)
}
#[cfg(unix)]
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
fn import_directory(old:&Path,new:&Path)->Result<(),String> {
    if new.exists() || !old.exists() {return Ok(());}
    let meta=fs::symlink_metadata(old).map_err(|e|e.to_string())?;
    if !meta.is_dir() || !sys::owned_by_user(&meta) {return Err("Previous app directory is not owned by this user".into());}
    fs::rename(old,new).map_err(|e|format!("Could not import previous app data: {e}"))
}
#[cfg(unix)]
fn data_root() -> Result<PathBuf, String> { base("XDG_DATA_HOME", ".local/share") }
/// %LOCALAPPDATA% holds per-user application data on Windows.
#[cfg(windows)]
fn data_root() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("LOCALAPPDATA is not set")?;
    if !root.is_absolute() { return Err("LOCALAPPDATA must be an absolute path".into()); }
    Ok(root)
}
pub fn data_dir() -> Result<PathBuf, String> {
    let root=data_root()?;
    let new=root.join("rustvpn");
    static IMPORTED:std::sync::OnceLock<Result<(),String>>=std::sync::OnceLock::new();
    IMPORTED.get_or_init(||import_directory(&root.join(crate::legacy::DATA_DIR),&new)).clone()?;
    Ok(new)
}
pub fn text(path: &Path) -> Result<&str, String> { path.to_str().ok_or_else(|| "Path is not valid UTF-8".into()) }
pub fn private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_dir() || !sys::owned_by_user(&m) { return Err(format!("Unsafe user directory: {}", path.display())); }
    sys::restrict_dir(path)
}
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid application path")?;
    private_dir(parent)?;
    write_private_file(path, bytes)
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid application path")?;
    let metadata = fs::symlink_metadata(parent).map_err(|error| error.to_string())?;
    if !metadata.is_dir() || !sys::owned_by_user(&metadata) || sys::shared_writable(&metadata) {
        return Err(format!("Unsafe parent directory: {}", parent.display()));
    }
    let temporary = parent.join(format!(".rustvpn-{}-{}.tmp",
        std::process::id(), path.file_name().ok_or("Invalid filename")?.to_string_lossy()));
    let result = (|| {
        let mut file = sys::create_private_file(&temporary).map_err(|e| e.to_string())?;
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(temporary);
    result
}
pub fn lock() -> Result<File, String> {
    let directory = data_dir()?; private_dir(&directory)?;
    sys::lock_file(&directory.join("control.lock"))
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn imports_existing_identity_and_preserves_an_existing_destination() {
        let root=std::env::temp_dir().join(format!("rustvpn-import-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
        let _cleanup=Cleanup(root.clone());
        let old=root.join("previous");let new=root.join("rustvpn");
        private_dir(&old).unwrap(); fs::write(old.join("profile.uuid"),"existing-uuid").unwrap();
        import_directory(&old,&new).unwrap();
        assert!(!old.exists()); assert_eq!(fs::read_to_string(new.join("profile.uuid")).unwrap(),"existing-uuid");
        private_dir(&old).unwrap();fs::write(old.join("profile.uuid"),"other-uuid").unwrap();
        import_directory(&old,&new).unwrap();
        assert_eq!(fs::read_to_string(new.join("profile.uuid")).unwrap(),"existing-uuid");
        assert!(old.exists());
    }
}
