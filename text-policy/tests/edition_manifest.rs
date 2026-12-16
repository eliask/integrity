#![allow(clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsValue, ParseLimits};
#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;
use sha256::{Sha256, hex_digest, sha256_hex};

use text_policy::Edition;

const EDITION_MANIFEST_DOMAIN: &[u8] = b"text-policy-edition-manifest-v1\0";

fn manifest_digest(manifest_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(EDITION_MANIFEST_DOMAIN);
    hasher.update(manifest_json.as_bytes());
    hex_digest(&hasher.finalize())
}

#[test]
fn sha256_matches_fips_180_4_vectors_and_streaming() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let msg_56 = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        sha256_hex(msg_56),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );

    // Chunked updates across the 55/56/64/128-byte boundaries.
    let pattern = vec![b'z'; 193];
    let expected = sha256_hex(&pattern);
    for chunk_size in [1usize, 3, 7, 55, 56, 63, 64, 65] {
        let mut hasher = Sha256::new();
        for chunk in pattern.chunks(chunk_size) {
            hasher.update(chunk);
        }
        assert_eq!(hex_digest(&hasher.finalize()), expected);
    }
}

#[test]
fn every_installed_edition_digest_hashes_its_domain_and_canonical_manifest() {
    assert!(!Edition::installed().is_empty());
    for &edition in Edition::installed() {
        let manifest = edition.manifest_json();
        let reparsed = JcsValue::parse_with_limits(
            manifest.as_bytes(),
            ParseLimits::new(1024 * 1024, 32, 4096, 4096),
        )
        .unwrap();
        assert_eq!(reparsed.to_canonical_string(), manifest, "{}", edition.id());
        assert_eq!(
            edition.digest(),
            manifest_digest(manifest),
            "{}",
            edition.id()
        );
    }
}

#[test]
fn edition_manifest_matches_the_independent_vector() {
    let vectors = JcsValue::parse_with_limits(
        include_bytes!("../spec/vectors/vectors.json"),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .unwrap();
    let edition_vector = vectors
        .as_object()
        .unwrap()
        .get("edition")
        .unwrap()
        .as_object()
        .unwrap();
    let expected_canonical = edition_vector.get("canonical").unwrap().as_str().unwrap();
    let expected_sha256 = edition_vector.get("sha256").unwrap().as_str().unwrap();
    let manifest = edition_vector.get("manifest").unwrap();

    assert_eq!(manifest.to_canonical_string(), expected_canonical);
    assert_eq!(Edition::U18_0_2026.manifest_json(), expected_canonical);
    assert_eq!(manifest_digest(expected_canonical), expected_sha256);
    assert_eq!(Edition::U18_0_2026.digest(), expected_sha256);
}
