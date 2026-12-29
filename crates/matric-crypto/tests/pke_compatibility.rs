//! Stored PKE data from Fortemi 004a842abbc4 (x25519-dalek 2.0.1).
//! The private key is the public test vector [42; 32] from pke::key_storage.
//! Keep the original encrypted bytes fixed across dependency upgrades.

use base64::{engine::general_purpose::STANDARD, Engine};
use matric_crypto::pke::{
    decrypt_pke, encrypt_pke, load_private_key, load_public_key, save_public_key,
};

const PUBLIC_KEY: &str = r#"{
  "version": 1,
  "public_key": "B6r/Pp/BZydVRPTDpqF82Dfy7G54zYpXsePfs8wDWnY=",
  "label": "fixture"
}"#;
const ENCRYPTED_PRIVATE_KEY: &str = concat!(
    "TU1QS0VLRVneAAAAeyJ2ZXJzaW9uIjoxLCJrZGYiOiJhcmdvbjJpZCIsImtkZl9wYXJhbXMiOnsibWVt",
    "b3J5X2tpYiI6NjU1MzYsIml0ZXJhdGlvbnMiOjMsInBhcmFsbGVsaXNtIjo0fSwic2FsdCI6IkJxbEJL",
    "NzQ0WHJBdDcyTzBxaTZycUVaN3pLYkxUdXBBUjFyY1dCVnFSa0E9Iiwibm9uY2UiOiJ4d2duS0RzMXZY",
    "bHFITWNXIiwiY3JlYXRlZF9hdCI6IjIwMjYtMTItMjlUMDY6NTE6MzkuNDk4NzA4MTcwWiJ9fIaYzgiI",
    "pkHbFJXOvjuCaT1V7NuVVMfjsNttNMtTObag3sOmlPjvOHfMD7yE/IvB",
);
const CIPHERTEXT: &str = concat!(
    "TU1QS0UwMQp4AQAAeyJ2ZXJzaW9uIjoxLCJlcGhlbWVyYWxfcHVia2V5IjoibE9vTVJUd01rK3JxOTBh",
    "VWs0WlhucUg1M1pjTUlVUWJscy9EMitSTnVWUT0iLCJyZWNpcGllbnRzIjpbeyJhZGRyZXNzIjoibW06",
    "U1lmZzJZTGlob0N4S0M1QTFUaUNqRTRUMXgyR0p2QWdYIiwiZW5jcnlwdGVkX2RlayI6Ikh6TUhSb0lm",
    "SkRuSnR6Um5FQTZCWjNiaEQ0V3lpNisyMjhqS3hJWUhXVEFVa29HUG5XejFvTk0yS2dUTStxeCsiLCJk",
    "ZWtfbm9uY2UiOiJ3QzJRY3VZODFOQXNscGptIn1dLCJkYXRhX25vbmNlIjoiU0lJeUY3eVFoVUpRdDdl",
    "USIsIm9yaWdpbmFsX2ZpbGVuYW1lIjoiZml4dHVyZS50eHQiLCJjcmVhdGVkX2F0IjoiMjAyNi0xMi0y",
    "OVQwNjo1MTozOS40OTkwNTcwMDcrMDA6MDAifU+yRuBHpQ5r4QwERZFCQY/3kM61xulGpzKNxlqnfVrx",
    "WUdFgw==",
);

#[test]
fn dalek_2_stored_keys_and_ciphertext_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let private_path = dir.path().join("private.key");
    let public_path = dir.path().join("public.key");
    std::fs::write(
        &private_path,
        STANDARD.decode(ENCRYPTED_PRIVATE_KEY).unwrap(),
    )
    .unwrap();
    std::fs::write(&public_path, PUBLIC_KEY).unwrap();

    let private = load_private_key(&private_path, "fixture-only-1352").unwrap();
    let public = load_public_key(&public_path).unwrap();
    assert_eq!(private.as_bytes(), &[42; 32]);
    assert_eq!(private.public_key(), public);
    assert_eq!(
        public.to_address().to_string(),
        "mm:SYfg2YLihoCxKC5A1TiCjE4T1x2GJvAgX"
    );
    save_public_key(&public, &public_path, Some("fixture")).unwrap();
    assert_eq!(std::fs::read_to_string(public_path).unwrap(), PUBLIC_KEY);

    let legacy = STANDARD.decode(CIPHERTEXT).unwrap();
    let (plaintext, header) = decrypt_pke(&legacy, &private).unwrap();
    assert_eq!(plaintext, b"Fortemi PKE fixture\n");
    assert_eq!(header.original_filename.as_deref(), Some("fixture.txt"));
    assert_eq!(header.recipients[0].address, public.to_address());

    let fresh = encrypt_pke(&plaintext, &[public], header.original_filename).unwrap();
    assert_eq!(decrypt_pke(&fresh, &private).unwrap().0, plaintext);
}
