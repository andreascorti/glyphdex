//! Ed25519 signatures of the manifest and the artifacts, and key rotation
//! (ADR 0017).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use crate::error::{Error, Result};
use crate::manifest::Manifest;

/// The public keys this build trusts, base64. A release build embeds its own
/// key here; the private half lives only in the `UPDATE_SIGNING_KEY` secret.
pub const TRUSTED_PUBLIC_KEYS: &[&str] = &[crate::EMBEDDED_PUBLIC_KEY];

pub fn parse_public_key(b64: &str) -> Result<VerifyingKey> {
    let bytes = B64
        .decode(b64.trim())
        .map_err(|e| Error::BadSignature(format!("public key: {e}")))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Error::BadSignature("public key is not 32 bytes".into()))?;
    VerifyingKey::from_bytes(&arr).map_err(|e| Error::BadSignature(format!("public key: {e}")))
}

/// The keys compiled into this build.
pub fn embedded_keys() -> Vec<VerifyingKey> {
    TRUSTED_PUBLIC_KEYS
        .iter()
        .filter_map(|k| parse_public_key(k).ok())
        .collect()
}

pub fn verify(key: &VerifyingKey, message: &[u8], signature_b64: &str) -> Result<()> {
    let bytes = B64
        .decode(signature_b64.trim())
        .map_err(|e| Error::BadSignature(format!("signature: {e}")))?;
    let sig = Signature::from_slice(&bytes)
        .map_err(|e| Error::BadSignature(format!("signature: {e}")))?;
    key.verify(message, &sig)
        .map_err(|_| Error::BadSignature("does not match the key".into()))
}

/// What the old key signs to announce a new key.
pub fn rotation_message(new_public_key: &[u8; 32]) -> Vec<u8> {
    let mut msg = b"glyphdex-update-key-rotation-v1:".to_vec();
    msg.extend_from_slice(new_public_key);
    msg
}

/// Verifies the signed manifest and returns the key that vouches for it: a
/// trusted key, or a new key announced by the manifest's `rotation` block that
/// a trusted key signed. Artifacts of this release must verify with this key.
pub fn resolve_manifest_key(
    trusted: &[VerifyingKey],
    manifest: &Manifest,
    manifest_bytes: &[u8],
    manifest_signature: &str,
) -> Result<VerifyingKey> {
    for key in trusted {
        if verify(key, manifest_bytes, manifest_signature).is_ok() {
            return Ok(*key);
        }
    }
    if let Some(rotation) = &manifest.rotation {
        let new_key = parse_public_key(&rotation.new_public_key)?;
        let message = rotation_message(new_key.as_bytes());
        let announced = trusted
            .iter()
            .any(|key| verify(key, &message, &rotation.signature).is_ok());
        if announced {
            verify(&new_key, manifest_bytes, manifest_signature)?;
            return Ok(new_key);
        }
    }
    Err(Error::BadSignature(
        "the manifest is not signed by a trusted key".into(),
    ))
}

// Signing side, used by the release tool and the tests.

/// Reads a base64 private key (the 32 byte seed).
pub fn parse_signing_key(b64: &str) -> Result<SigningKey> {
    let bytes = B64
        .decode(b64.trim())
        .map_err(|e| Error::BadSignature(format!("private key: {e}")))?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Error::BadSignature("private key is not 32 bytes".into()))?;
    Ok(SigningKey::from_bytes(&seed))
}

pub fn sign(key: &SigningKey, message: &[u8]) -> String {
    B64.encode(key.sign(message).to_bytes())
}

pub fn public_key_b64_of(key: &VerifyingKey) -> String {
    B64.encode(key.as_bytes())
}

pub fn public_key_b64(key: &SigningKey) -> String {
    B64.encode(key.verifying_key().as_bytes())
}

/// A fresh keypair from the operating system's random source.
pub fn generate_signing_key() -> Result<SigningKey> {
    use std::io::Read;
    let mut seed = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut seed)?;
    Ok(SigningKey::from_bytes(&seed))
}

/// The signed announcement of `new` made by `old`, for the manifest.
pub fn make_rotation(old: &SigningKey, new: &SigningKey) -> crate::manifest::Rotation {
    let new_pk = new.verifying_key();
    crate::manifest::Rotation {
        new_public_key: B64.encode(new_pk.as_bytes()),
        signature: sign(old, &rotation_message(new_pk.as_bytes())),
    }
}

pub fn private_key_b64(key: &SigningKey) -> String {
    B64.encode(key.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    fn manifest(rotation: Option<crate::manifest::Rotation>) -> (Manifest, Vec<u8>) {
        let mut m = Manifest::parse(br#"{"version":"1.0.0","platforms":{}}"#).unwrap();
        m.rotation = rotation;
        let bytes = serde_json::to_vec(&m).unwrap();
        (m, bytes)
    }

    #[test]
    fn signature_round_trip_and_tamper() {
        let k = key(1);
        let sig = sign(&k, b"hello");
        assert!(verify(&k.verifying_key(), b"hello", &sig).is_ok());
        assert!(verify(&k.verifying_key(), b"hellO", &sig).is_err());
        assert!(verify(&key(2).verifying_key(), b"hello", &sig).is_err());
        assert!(verify(&k.verifying_key(), b"hello", "!!notbase64").is_err());
    }

    #[test]
    fn manifest_signed_by_trusted_key() {
        let (m, bytes) = manifest(None);
        let sig = sign(&key(1), &bytes);
        let got = resolve_manifest_key(&[key(1).verifying_key()], &m, &bytes, &sig).unwrap();
        assert_eq!(got, key(1).verifying_key());
        let bad = sign(&key(9), &bytes);
        assert!(resolve_manifest_key(&[key(1).verifying_key()], &m, &bytes, &bad).is_err());
    }

    #[test]
    fn rotation_announced_by_old_key_is_accepted() {
        let (old, new) = (key(1), key(2));
        let (m, bytes) = manifest(Some(make_rotation(&old, &new)));
        let sig = sign(&new, &bytes);
        let got = resolve_manifest_key(&[old.verifying_key()], &m, &bytes, &sig).unwrap();
        assert_eq!(got, new.verifying_key());
    }

    #[test]
    fn rotation_not_signed_by_a_trusted_key_is_refused() {
        let (old, new, attacker) = (key(1), key(2), key(3));
        let (m, bytes) = manifest(Some(make_rotation(&attacker, &new)));
        let sig = sign(&new, &bytes);
        assert!(resolve_manifest_key(&[old.verifying_key()], &m, &bytes, &sig).is_err());
    }

    #[test]
    fn rotation_with_a_manifest_not_signed_by_the_new_key_is_refused() {
        let (old, new) = (key(1), key(2));
        let (m, bytes) = manifest(Some(make_rotation(&old, &new)));
        let sig = sign(&key(7), &bytes);
        assert!(resolve_manifest_key(&[old.verifying_key()], &m, &bytes, &sig).is_err());
    }

    #[test]
    fn private_key_round_trip() {
        let k = key(5);
        let back = parse_signing_key(&private_key_b64(&k)).unwrap();
        assert_eq!(back.to_bytes(), k.to_bytes());
        assert!(parse_signing_key("AAAA").is_err());
    }
}
