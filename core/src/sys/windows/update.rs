//! SHA-256 for release assets using Windows CNG.
pub(crate) fn sha256_file(path: &std::path::Path) -> Result<String, String> {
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
