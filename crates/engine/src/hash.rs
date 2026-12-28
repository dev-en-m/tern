use std::ptr::null_mut;

use aws_lc_sys::{EVP_Digest, EVP_MD, EVP_md4, EVP_md5, EVP_sha1, EVP_sha256, EVP_sha512, HMAC};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
    Md4,
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Hash {
    pub fn function(self) -> *const EVP_MD {
        unsafe {
            match self {
                Self::Md4 => EVP_md4(),
                Self::Md5 => EVP_md5(),
                Self::Sha1 => EVP_sha1(),
                Self::Sha256 => EVP_sha256(),
                Self::Sha512 => EVP_sha512(),
            }
        }
    }
}

pub fn hash(kind: Hash, data: &[u8]) -> Vec<u8> {
    let mut out = [0; 64];
    let mut length = 0;
    let done = unsafe {
        EVP_Digest(
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr(),
            &mut length,
            kind.function(),
            null_mut(),
        )
    };
    assert_eq!(done, 1, "the hash function works");
    out[..length as usize].to_vec()
}

pub fn hmac(kind: Hash, key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = [0; 64];
    let mut length = 0;
    let done = unsafe {
        HMAC(
            kind.function(),
            key.as_ptr().cast(),
            key.len(),
            data.as_ptr(),
            data.len(),
            out.as_mut_ptr(),
            &mut length,
        )
    };
    assert!(!done.is_null(), "the hash function works");
    out[..length as usize].to_vec()
}

pub fn hex(kind: Hash, text: &str) -> String {
    let bytes = hash(kind, text.as_bytes());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
