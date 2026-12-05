//! DPAPI round trips for the current user (no real secrets involved).

use sofa_core::secret::{self, SecretError};

#[test]
fn protect_unprotect_round_trip() {
    let plain = b"steamgriddb-test-key-123";
    let blob = secret::protect(plain).unwrap();
    assert_ne!(blob.as_slice(), plain.as_slice());
    assert_eq!(secret::unprotect(&blob).unwrap(), plain);
}

#[test]
fn empty_round_trip() {
    let blob = secret::protect(b"").unwrap();
    assert!(secret::unprotect(&blob).unwrap().is_empty());
}

#[test]
fn tampered_blob_fails() {
    let mut blob = secret::protect(b"value").unwrap();
    let last = blob.len() - 1;
    blob[last] ^= 0xff;
    assert!(matches!(
        secret::unprotect(&blob),
        Err(SecretError::Dpapi(_))
    ));
}

#[test]
fn store_load_remove() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(secret::load(dir.path(), "steam_api-key").unwrap(), None);
    secret::store(dir.path(), "steam_api-key", "s3cr3t é").unwrap();
    let file = dir.path().join("secrets").join("steam_api-key.bin");
    let raw = std::fs::read(&file).unwrap();
    assert!(
        !raw.windows(6).any(|w| w == b"s3cr3t"),
        "stored in plain text"
    );
    assert_eq!(
        secret::load(dir.path(), "steam_api-key")
            .unwrap()
            .as_deref(),
        Some("s3cr3t é")
    );
    secret::store(dir.path(), "steam_api-key", "new").unwrap();
    assert_eq!(
        secret::load(dir.path(), "steam_api-key")
            .unwrap()
            .as_deref(),
        Some("new")
    );
    secret::remove(dir.path(), "steam_api-key").unwrap();
    assert!(!file.exists());
    secret::remove(dir.path(), "steam_api-key").unwrap();
}

#[test]
fn rejects_bad_names() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["", "../x", r"a\b", "a.b", "a b", "ключ"] {
        assert!(
            matches!(
                secret::store(dir.path(), name, "v"),
                Err(SecretError::InvalidName(_))
            ),
            "{name:?} accepted"
        );
        assert!(matches!(
            secret::load(dir.path(), name),
            Err(SecretError::InvalidName(_))
        ));
    }
}
