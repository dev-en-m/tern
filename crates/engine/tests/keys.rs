use std::fs;
use std::path::Path;
use std::process::Command;

use engine::{random_bytes, sign, verify};

fn openssl(dir: &Path, args: &str) {
    let mut command = Command::new("/usr/bin/openssl");
    let output = command.args(args.split(' ')).current_dir(dir).output();
    assert!(output.unwrap().status.success(), "openssl {args}");
}

#[test]
fn keys_sign_and_verify() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    openssl(dir, "genrsa -out rsa.pem 2048");
    openssl(dir, "rsa -in rsa.pem -pubout -out rsa.pub");
    openssl(dir, "pkcs8 -topk8 -nocrypt -in rsa.pem -out rsa8.pem");
    for (name, curve) in [
        ("p256", "prime256v1"),
        ("p384", "secp384r1"),
        ("p521", "secp521r1"),
    ] {
        openssl(
            dir,
            &format!("ecparam -name {curve} -genkey -noout -out {name}.pem"),
        );
        openssl(dir, &format!("ec -in {name}.pem -pubout -out {name}.pub"));
    }
    let read = |name: &str| fs::read(dir.join(name)).unwrap();
    for (alg, private, public) in [
        ("RS256", "rsa8.pem", "rsa.pub"),
        ("RS384", "rsa.pem", "rsa.pub"),
        ("RS512", "rsa8.pem", "rsa.pub"),
        ("PS256", "rsa8.pem", "rsa.pub"),
        ("PS384", "rsa8.pem", "rsa.pub"),
        ("PS512", "rsa8.pem", "rsa.pub"),
        ("ES256", "p256.pem", "p256.pub"),
        ("ES384", "p384.pem", "p384.pub"),
        ("ES512", "p521.pem", "p521.pub"),
    ] {
        let signature = sign(alg, &read(private), b"text").unwrap();
        let check = |text: &[u8]| verify(alg, &read(public), text, &signature).unwrap();
        assert!(check(b"text"), "{alg}");
        assert!(!check(b"other"), "{alg}");
    }
    let e = sign("ES256", &read("rsa8.pem"), b"").unwrap_err();
    assert!(e.starts_with("The key is not valid for ES256"), "{e}");
    let e = sign("RS256", &read("p256.pem"), b"").unwrap_err();
    assert!(e.starts_with("The key is not valid for RS256"), "{e}");
}

#[test]
fn a_secret_signs_and_verifies() {
    for alg in ["HS256", "HS384", "HS512"] {
        let signature = sign(alg, b"key", b"hello").unwrap();
        assert!(verify(alg, b"key", b"hello", &signature).unwrap());
        assert!(!verify(alg, b"other", b"hello", &signature).unwrap());
        assert!(!verify(alg, b"key", b"hello", "?").unwrap());
    }
}

#[test]
fn a_wrong_key_or_algorithm_is_an_error() {
    let message = "The algorithm XX is not supported.";
    assert_eq!(sign("XX", b"", b"").unwrap_err(), message);
    assert_eq!(verify("XX", b"", b"", "").unwrap_err(), message);
    let message = "The key is not valid.";
    assert_eq!(sign("RS256", b"x", b"").unwrap_err(), message);
    assert_eq!(sign("ES256", b"x", b"").unwrap_err(), message);
    assert_eq!(verify("RS256", b"x", b"", "").unwrap_err(), message);
}

#[test]
fn random_bytes_have_the_size() {
    assert_eq!(random_bytes(20).len(), 20);
    assert_ne!(random_bytes(20), random_bytes(20));
}
