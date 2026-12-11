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
fn import_directory(old:&Path,new:&Path)->Result<(),String> {
    if new.exists() || !old.exists() {return Ok(());}
    let meta=fs::symlink_metadata(old).map_err(|e|e.to_string())?;
    if !meta.is_dir() || meta.uid()!=uid() {return Err("Previous app directory is not owned by this user".into());}
    fs::rename(old,new).map_err(|e|format!("Could not import previous app data: {e}"))
}
pub fn data_dir() -> Result<PathBuf, String> {
    let root=base("XDG_DATA_HOME", ".local/share")?;
    let new=root.join("rustvpn");
    static IMPORTED:std::sync::OnceLock<Result<(),String>>=std::sync::OnceLock::new();
    IMPORTED.get_or_init(||import_directory(&root.join(crate::legacy::DATA_DIR),&new)).clone()?;
    Ok(new)
}
pub fn text(path: &Path) -> Result<&str, String> { path.to_str().ok_or_else(|| "Path is not valid UTF-8".into()) }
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
    let temporary = parent.join(format!(".rustvpn-{}-{}.tmp",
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
