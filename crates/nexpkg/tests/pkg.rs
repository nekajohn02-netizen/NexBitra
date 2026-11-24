use nexpkg::{hex, sha256::sha256, Manifest, Package, PkgError, SectionKind};

#[test]
fn sha256_vectors() {
    assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(
        hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(hex(&sha256(&million)), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
}

fn sample() -> Package {
    let m = Manifest { name: "hello".into(), entry: "main.nx".into(), version: "1.0.0".into(), capabilities: vec!["console".into()], ..Default::default() };
    let mut p = Package::new();
    p.add(SectionKind::Manifest, "Nex.toml", m.to_text().into_bytes()).unwrap();
    p.add(SectionKind::Code, "main.nx", b"println(\"hi\");".to_vec()).unwrap();
    p
}

#[test]
fn roundtrip() {
    let p = sample();
    let bytes = p.to_bytes();
    let q = Package::parse(&bytes).unwrap();
    assert_eq!(p, q);
    assert_eq!(q.manifest().unwrap().name, "hello");
    assert!(q.manifest().unwrap().has_capability("console"));
    assert_eq!(q.entry_code().unwrap(), "println(\"hi\");");
}

#[test]
fn tamper_and_truncation_detected() {
    let mut bytes = sample().to_bytes();
    let n = bytes.len();
    bytes[n - 40] ^= 1;
    assert_eq!(Package::parse(&bytes), Err(PkgError::HashMismatch));
    assert_eq!(Package::parse(&bytes[..n - 1]), Err(PkgError::LengthMismatch));
    assert_eq!(Package::parse(&[b'x'; 128]), Err(PkgError::BadMagic));
}
