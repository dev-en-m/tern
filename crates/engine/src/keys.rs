use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{self as sig, EcdsaKeyPair, RsaKeyPair, UnparsedPublicKey};
use aws_lc_rs::{hmac, rand};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

pub fn random_bytes(size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    rand::fill(&mut bytes).expect("the system gives random bytes");
    bytes
}

fn unknown(alg: &str) -> String {
    format!("The algorithm {alg} is not supported.")
}

fn hmac_key(alg: &str, key: &[u8]) -> Option<hmac::Key> {
    let kind = match alg {
        "HS256" => hmac::HMAC_SHA256,
        "HS384" => hmac::HMAC_SHA384,
        "HS512" => hmac::HMAC_SHA512,
        _ => return None,
    };
    Some(hmac::Key::new(kind, key))
}

fn der_of(pem: &[u8]) -> Result<Vec<u8>, String> {
    let pem = String::from_utf8_lossy(pem);
    let text: String = pem
        .split("-----")
        .nth(2)
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    let der = STANDARD.decode(text).ok().filter(|der| !der.is_empty());
    der.ok_or_else(|| "The key is not valid.".into())
}

fn rsa_signature(alg: &str, key: &[u8], text: &[u8]) -> Result<Vec<u8>, String> {
    let padding: &dyn sig::RsaEncoding = match alg {
        "RS256" => &sig::RSA_PKCS1_SHA256,
        "RS384" => &sig::RSA_PKCS1_SHA384,
        "RS512" => &sig::RSA_PKCS1_SHA512,
        "PS256" => &sig::RSA_PSS_SHA256,
        "PS384" => &sig::RSA_PSS_SHA384,
        "PS512" => &sig::RSA_PSS_SHA512,
        _ => return Err(unknown(alg)),
    };
    let der = der_of(key)?;
    let pair = RsaKeyPair::from_pkcs8(&der)
        .or_else(|_| RsaKeyPair::from_der(&der))
        .map_err(|e| format!("The key is not valid for {alg}: {e}"))?;
    let mut signature = vec![0; pair.public_modulus_len()];
    pair.sign(padding, &SystemRandom::new(), text, &mut signature)
        .expect("a valid key signs");
    Ok(signature)
}

pub fn sign(alg: &str, key: &[u8], text: &[u8]) -> Result<String, String> {
    if let Some(key) = hmac_key(alg, key) {
        return Ok(URL_SAFE_NO_PAD.encode(hmac::sign(&key, text)));
    }
    let curve = match alg {
        "ES256" => &sig::ECDSA_P256_SHA256_FIXED_SIGNING,
        "ES384" => &sig::ECDSA_P384_SHA384_FIXED_SIGNING,
        "ES512" => &sig::ECDSA_P521_SHA512_FIXED_SIGNING,
        _ => return Ok(URL_SAFE_NO_PAD.encode(rsa_signature(alg, key, text)?)),
    };
    let pair = EcdsaKeyPair::from_private_key_der(curve, &der_of(key)?)
        .map_err(|e| format!("The key is not valid for {alg}: {e}"))?;
    let signature = pair.sign(&SystemRandom::new(), text);
    Ok(URL_SAFE_NO_PAD.encode(signature.expect("a valid key signs")))
}

pub fn verify(alg: &str, key: &[u8], text: &[u8], signature: &str) -> Result<bool, String> {
    let signature = URL_SAFE_NO_PAD.decode(signature).unwrap_or_default();
    if let Some(key) = hmac_key(alg, key) {
        return Ok(hmac::verify(&key, text, &signature).is_ok());
    }
    let kind: &'static dyn sig::VerificationAlgorithm = match alg {
        "RS256" => &sig::RSA_PKCS1_2048_8192_SHA256,
        "RS384" => &sig::RSA_PKCS1_2048_8192_SHA384,
        "RS512" => &sig::RSA_PKCS1_2048_8192_SHA512,
        "PS256" => &sig::RSA_PSS_2048_8192_SHA256,
        "PS384" => &sig::RSA_PSS_2048_8192_SHA384,
        "PS512" => &sig::RSA_PSS_2048_8192_SHA512,
        "ES256" => &sig::ECDSA_P256_SHA256_FIXED,
        "ES384" => &sig::ECDSA_P384_SHA384_FIXED,
        "ES512" => &sig::ECDSA_P521_SHA512_FIXED,
        _ => return Err(unknown(alg)),
    };
    let key = UnparsedPublicKey::new(kind, der_of(key)?);
    Ok(key.verify(text, &signature).is_ok())
}
