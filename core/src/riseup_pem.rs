//! Validate Riseup PEM credentials using the same libcrypto as OpenVPN.
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut, NonNull};

type Ptr = *mut c_void;
type Password = Option<unsafe extern "C" fn(*mut c_char, c_int, c_int, Ptr) -> c_int>;

// Windows links OpenSSL's static libcrypto into the application instead.
#[cfg_attr(unix, link(name = "crypto"))]
extern "C" {
    fn BIO_new_mem_buf(data: *const c_void, len: c_int) -> Ptr;
    fn BIO_free(bio: Ptr) -> c_int;
    fn PEM_read_bio_X509(bio: Ptr, value: *mut Ptr, password: Password, data: Ptr) -> Ptr;
    fn PEM_read_bio_PrivateKey(bio: Ptr, value: *mut Ptr, password: Password, data: Ptr) -> Ptr;
    fn X509_free(cert: Ptr);
    fn X509_get0_notAfter(cert: Ptr) -> *const c_void;
    fn X509_get_pubkey(cert: Ptr) -> Ptr;
    fn ASN1_TIME_diff(days: *mut c_int, seconds: *mut c_int, from: *const c_void, to: *const c_void) -> c_int;
    fn EVP_PKEY_free(key: Ptr);
    fn EVP_PKEY_eq(a: Ptr, b: Ptr) -> c_int;
    fn EVP_PKEY_CTX_new(key: Ptr, engine: Ptr) -> Ptr;
    fn EVP_PKEY_CTX_free(context: Ptr);
    fn EVP_PKEY_check(context: Ptr) -> c_int;
}

struct Owned {
    pointer: NonNull<c_void>,
    free: unsafe extern "C" fn(Ptr),
}

impl Owned {
    fn new(pointer: Ptr, free: unsafe extern "C" fn(Ptr), error: &str) -> Result<Self, String> {
        let pointer = NonNull::new(pointer).ok_or_else(|| error.to_owned())?;
        Ok(Self { pointer, free })
    }

    fn as_ptr(&self) -> Ptr { self.pointer.as_ptr() }
}

impl Drop for Owned {
    fn drop(&mut self) { unsafe { (self.free)(self.as_ptr()); } }
}

unsafe extern "C" fn free_bio(bio: Ptr) { unsafe { BIO_free(bio); } }

// Credentials are provisioned without a passphrase. A background attempt must never prompt.
unsafe extern "C" fn no_password(_: *mut c_char, _: c_int, _: c_int, _: Ptr) -> c_int { 0 }

fn read_pem(
    bytes: &[u8],
    parse: unsafe extern "C" fn(Ptr, *mut Ptr, Password, Ptr) -> Ptr,
    free: unsafe extern "C" fn(Ptr),
    error: &str,
) -> Result<Owned, String> {
    let length = c_int::try_from(bytes.len()).map_err(|_| "PEM file is too large.")?;
    // The memory BIO borrows bytes only for this synchronous parse.
    let bio = Owned::new(unsafe { BIO_new_mem_buf(bytes.as_ptr().cast(), length) }, free_bio, "Could not read PEM data.")?;
    Owned::new(unsafe { parse(bio.as_ptr(), null_mut(), Some(no_password), null_mut()) }, free, error)
}

fn current_certificate(bytes: &[u8]) -> Result<Owned, String> {
    let cert = read_pem(bytes, PEM_read_bio_X509, X509_free, "Invalid Riseup certificate.")?;
    let (mut days, mut seconds) = (0, 0);
    let valid = unsafe { ASN1_TIME_diff(&mut days, &mut seconds, null(), X509_get0_notAfter(cert.as_ptr())) };
    if valid != 1 || i64::from(days) * 86_400 + i64::from(seconds) < 7 * 86_400 {
        return Err("Riseup certificate expires within seven days.".into());
    }
    Ok(cert)
}

pub(crate) fn validate_ca(bytes: &[u8]) -> Result<(), String> {
    current_certificate(bytes).map(drop)
}

pub(crate) fn validate_client(bytes: &[u8]) -> Result<(), String> {
    // The issuing CA can differ from the server CA. Check the key pair here,
    // then let the provider validate the client certificate in the handshake.
    let cert = current_certificate(bytes)?;
    let key = read_pem(bytes, PEM_read_bio_PrivateKey, EVP_PKEY_free, "Invalid Riseup private key.")?;
    let public = Owned::new(unsafe { X509_get_pubkey(cert.as_ptr()) }, EVP_PKEY_free, "Missing Riseup public key.")?;
    if unsafe { EVP_PKEY_eq(public.as_ptr(), key.as_ptr()) } != 1 {
        return Err("Riseup certificate and private key do not match.".into());
    }
    let context = Owned::new(
        unsafe { EVP_PKEY_CTX_new(key.as_ptr(), null_mut()) },
        EVP_PKEY_CTX_free,
        "Could not validate the Riseup private key.",
    )?;
    if unsafe { EVP_PKEY_check(context.as_ptr()) } != 1 {
        return Err("Invalid Riseup private key.".into());
    }
    Ok(())
}
