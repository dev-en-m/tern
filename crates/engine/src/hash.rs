use std::ptr::null_mut;

use aws_lc_sys::{EVP_Digest, EVP_md5, EVP_sha1, EVP_sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
    Md5,
    Sha1,
    Sha256,
}

pub fn hash(kind: Hash, data: &[u8]) -> Vec<u8> {
    let mut out = [0; 64];
    let mut length = 0;
    let done = unsafe {
        let kind = match kind {
            Hash::Md5 => EVP_md5(),
            Hash::Sha1 => EVP_sha1(),
            Hash::Sha256 => EVP_sha256(),
        };
        EVP_Digest(
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr(),
            &mut length,
            kind,
            null_mut(),
        )
    };
    assert_eq!(done, 1, "the hash function works");
    out[..length as usize].to_vec()
}

pub fn hex(kind: Hash, text: &str) -> String {
    let bytes = hash(kind, text.as_bytes());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
