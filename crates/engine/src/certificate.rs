use std::ffi::{CString, c_int};
use std::iter;
use std::ptr::{null, null_mut};
use std::slice;

use aws_lc_sys::{
    BIO, BIO_free, BIO_mem_contents, BIO_new, BIO_new_mem_buf, BIO_s_mem, ERR_clear_error,
    EVP_DigestSign, EVP_DigestSignInit, EVP_MD_CTX_free, EVP_MD_CTX_new, EVP_PKEY, EVP_PKEY_free,
    OPENSSL_sk_free, OPENSSL_sk_pop, PEM_read_bio_PrivateKey, PEM_write_bio_PrivateKey,
    PEM_write_bio_X509, PKCS12_free, PKCS12_parse, X509, X509_free, d2i_PKCS12,
};

use crate::hash::Hash;

struct Owned<T>(*mut T, unsafe extern "C" fn(*mut T));

impl<T> Owned<T> {
    fn new(pointer: *mut T, free: unsafe extern "C" fn(*mut T)) -> Option<Self> {
        (!pointer.is_null()).then_some(Self(pointer, free))
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}

unsafe extern "C" fn free_bio(bio: *mut BIO) {
    unsafe { BIO_free(bio) };
}

fn pem(write: impl Fn(*mut BIO) -> c_int) -> Option<Vec<u8>> {
    unsafe {
        let bio = Owned::new(BIO_new(BIO_s_mem()), free_bio)?;
        let (mut data, mut length) = (null(), 0);
        let done = write(bio.0) == 1 && BIO_mem_contents(bio.0, &mut data, &mut length) == 1;
        done.then(|| slice::from_raw_parts(data, length).to_vec())
    }
}

fn key_pem(key: &Owned<EVP_PKEY>) -> Option<Vec<u8>> {
    pem(|bio| unsafe { PEM_write_bio_PrivateKey(bio, key.0, null(), null(), 0, None, null_mut()) })
}

fn certificate_pem(certificate: &Owned<X509>) -> Option<Vec<u8>> {
    pem(|bio| unsafe { PEM_write_bio_X509(bio, certificate.0) })
}

fn read_key(data: &[u8], passphrase: &str) -> Option<Owned<EVP_PKEY>> {
    let passphrase = CString::new(passphrase).ok()?;
    let length = data.len().try_into().ok()?;
    unsafe {
        let bio = Owned::new(BIO_new_mem_buf(data.as_ptr().cast(), length), free_bio)?;
        let user = passphrase.as_ptr().cast_mut().cast();
        let key = PEM_read_bio_PrivateKey(bio.0, null_mut(), None, user);
        ERR_clear_error();
        Owned::new(key, EVP_PKEY_free)
    }
}

pub fn decrypt_key(data: &[u8], passphrase: &str) -> Option<Vec<u8>> {
    key_pem(&read_key(data, passphrase)?)
}

pub fn sign(kind: Hash, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let key = read_key(key, "")?;
    unsafe {
        let context = Owned::new(EVP_MD_CTX_new(), EVP_MD_CTX_free)?;
        let function = kind.function();
        let mut length = 0;
        let mut run = |out| EVP_DigestSign(context.0, out, &mut length, data.as_ptr(), data.len());
        let ready = EVP_DigestSignInit(context.0, null_mut(), function, null_mut(), key.0) == 1;
        let sized = ready && run(null_mut()) == 1;
        let mut out = vec![0; if sized { length } else { 0 }];
        let done = sized
            && EVP_DigestSign(
                context.0,
                out.as_mut_ptr(),
                &mut length,
                data.as_ptr(),
                data.len(),
            ) == 1;
        ERR_clear_error();
        out.truncate(length);
        done.then_some(out)
    }
}

pub fn pkcs12_to_pem(data: &[u8], passphrase: &str) -> Option<Vec<u8>> {
    let passphrase = CString::new(passphrase).ok()?;
    unsafe {
        let mut start = data.as_ptr();
        let file = d2i_PKCS12(null_mut(), &mut start, data.len());
        ERR_clear_error();
        let file = Owned::new(file, PKCS12_free)?;
        let (mut key, mut certificate, mut others) = (null_mut(), null_mut(), null_mut());
        let read = PKCS12_parse(
            file.0,
            passphrase.as_ptr(),
            &mut key,
            &mut certificate,
            &mut others,
        );
        ERR_clear_error();
        if read != 1 {
            return None;
        }
        let key = Owned::new(key, EVP_PKEY_free);
        let mut certificates: Vec<Owned<X509>> = Vec::new();
        certificates.extend(Owned::new(certificate, X509_free));
        let others = Owned(others.cast(), OPENSSL_sk_free);
        let pop = || Owned::new(OPENSSL_sk_pop(others.0).cast(), X509_free);
        let chain: Vec<_> = iter::from_fn(pop).collect();
        certificates.extend(chain.into_iter().rev());
        let mut text = key_pem(&key?)?;
        for certificate in &certificates {
            text.extend(certificate_pem(certificate)?);
        }
        Some(text)
    }
}
