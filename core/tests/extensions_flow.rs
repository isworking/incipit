//! Extension lifecycle end to end: develop → bundle → install → discover →
//! update-detect → uninstall. No network: the index is a local struct.

use std::io::Write;
use std::path::PathBuf;

use incipit::extensions::{
    ExtensionRegistry, IndexEntry, fetch_index, scaffold, version_cmp,
};

fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("incipit-ext-flow-{}", uuid::Uuid::new_v4()))
}

fn bundle(dir: &PathBuf, id: &str, version: &str) -> PathBuf {
    // Scaffold, bump the version, zip it up.
    let src = scaffold(&dir.join("src"), id, "Test Backend").unwrap();

    let manifest_path = src.join("extension.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["version"] = serde_json::json!(version);
    std::fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();

    let zip_path = dir.join(format!("{id}-{version}.zip"));
    let file = std::fs::File::create(&zip_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);

    for entry in walk(&src) {
        let rel = entry.strip_prefix(&src).unwrap().to_string_lossy().to_string();
        let data = std::fs::read(&entry).unwrap();

        zip.start_file(rel, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }

    zip.finish().unwrap();

    zip_path
}

fn walk(dir: &PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();

    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();

        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }

    out
}

#[test]
fn extension_lifecycle() {
    let root = temp_root();
    let ext_dir = root.join("extensions");
    let state = root.join("state.json");

    // --- Develop -----------------------------------------------------------

    let scaffolded = scaffold(&root.join("src"), "demo-backend", "Demo Backend").unwrap();
    assert!(scaffolded.join("extension.json").exists());
    assert!(scaffolded.join("README.md").exists());

    // --- Bundle & install --------------------------------------------------

    let zip_path = bundle(&root, "demo-backend", "0.1.0");

    let mut registry = ExtensionRegistry::load(&ext_dir, &state).unwrap();
    assert_eq!(registry.all().iter().filter(|e| !e.builtin).count(), 0);

    let manifest = registry.install_zip(&zip_path).unwrap();
    assert_eq!(manifest.id, "demo-backend");
    assert_eq!(manifest.version, "0.1.0");

    // Discovered, enabled, and its scheme is declared.
    let installed = registry.get("demo-backend").unwrap();
    assert!(!installed.builtin);
    assert!(installed.enabled);
    assert_eq!(installed.manifest.storage_schemes(), vec!["demo-backend"]);

    // --- Enable / disable --------------------------------------------------

    registry.set_enabled("demo-backend", false).unwrap();
    assert!(!registry.get("demo-backend").unwrap().enabled);

    registry.set_enabled("demo-backend", true).unwrap();
    assert!(registry.get("demo-backend").unwrap().enabled);

    // --- Update detection --------------------------------------------------

    let index = vec![
        IndexEntry {
            id: "demo-backend".into(),
            name: "Demo Backend".into(),
            version: "0.2.0".into(),
            description: String::new(),
            author: String::new(),
            download_url: "https://example.invalid/demo-0.2.0.zip".into(),
            sha256: None,
            homepage: None,
        },
        IndexEntry {
            id: "other-thing".into(),
            name: "Not installed".into(),
            version: "9.9.9".into(),
            description: String::new(),
            author: String::new(),
            download_url: "https://example.invalid/other.zip".into(),
            sha256: None,
            homepage: None,
        },
        IndexEntry {
            id: "demo-backend-old".into(),
            name: "Installed but current".into(),
            version: "1.0.0".into(),
            description: String::new(),
            author: String::new(),
            download_url: "https://example.invalid/old.zip".into(),
            sha256: None,
            homepage: None,
        },
    ];

    let updates = registry.updates(&index);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].id, "demo-backend");
    assert_eq!(updates[0].installed_version, "0.1.0");
    assert_eq!(updates[0].available_version, "0.2.0");

    // Built-ins are never "updated" from an index.
    let builtin_index = vec![IndexEntry {
        id: "fs".into(),
        name: "Local Folder".into(),
        version: "99.0.0".into(),
        description: String::new(),
        author: String::new(),
        download_url: "https://example.invalid/fs.zip".into(),
        sha256: None,
        homepage: None,
    }];
    assert!(registry.updates(&builtin_index).is_empty());

    // --- Uninstall ---------------------------------------------------------

    registry.uninstall("demo-backend").unwrap();
    assert!(registry.get("demo-backend").is_none());
    assert!(!ext_dir.join("demo-backend").exists());

    // Cleanup
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn rejects_unsafe_bundles() {
    let root = temp_root();
    std::fs::create_dir_all(&root).unwrap();

    // A bundle that tries to escape the staging directory.
    let zip_path = root.join("evil.zip");
    let file = std::fs::File::create(&zip_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);

    zip.start_file("../escape.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"nope").unwrap();
    zip.finish().unwrap();

    let mut registry =
        ExtensionRegistry::load(&root.join("extensions"), &root.join("state.json")).unwrap();

    let err = registry.install_zip(&zip_path).unwrap_err();
    assert!(err.to_string().contains("unsafe path"), "got: {err}");

    // A bundle without a manifest is refused too.
    let zip_path = root.join("empty.zip");
    let file = std::fs::File::create(&zip_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"hi").unwrap();
    zip.finish().unwrap();

    let err = registry.install_zip(&zip_path).unwrap_err();
    assert!(err.to_string().contains("extension.json"), "got: {err}");

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compares_versions_numerically() {
    use std::cmp::Ordering::*;

    assert_eq!(version_cmp("1.2.10", "1.2.9"), Greater);
    assert_eq!(version_cmp("0.1.0", "0.1.0"), Equal);
    assert_eq!(version_cmp("v2.0", "1.9.9"), Greater);
    assert_eq!(version_cmp("1.0", "1.0.1"), Less);
    assert_eq!(version_cmp("banana", "apple"), Greater);
}

#[test]
fn index_parsing_rejects_garbage() {
    assert!(fetch_index("http://127.0.0.1:1/none").is_err());
}

/// A bundle can be signed by a publisher key, and a host policy can require
/// that signature before anything is installed.
#[test]
fn signature_gate_on_install() {
    use incipit::extensions::{
        SignatureScheme, SignatureStatus, SigningKeyPair, TrustStore, read_dir_files, sign_bundle,
    };

    let root = temp_root();
    std::fs::create_dir_all(&root).unwrap();

    let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();

    let mut trust = TrustStore::default();
    trust
        .add(
            "Test Publisher".into(),
            keypair.scheme,
            keypair.public_key_hex().unwrap(),
        )
        .unwrap();

    // --- signed bundle installs -------------------------------------------
    let src = scaffold(&root.join("signed"), "signed-ext", "Signed Backend").unwrap();
    let files = read_dir_files(&src).unwrap();
    let signature = sign_bundle(&files, &keypair);

    std::fs::write(
        src.join(incipit::extensions::SIG_FILE),
        serde_json::to_vec_pretty(&signature).unwrap(),
    )
    .unwrap();

    let signed_zip = zip_dir(&src, &root, "signed.zip");

    let mut registry = ExtensionRegistry::load(&root.join("ext"), &root.join("state.json"))
        .unwrap()
        .with_trust(trust.clone());
    registry.require_signature = true;

    registry.install_zip(&signed_zip).unwrap();

    assert!(matches!(
        registry.signature_status("signed-ext"),
        SignatureStatus::Signed { .. }
    ));

    // --- unsigned bundle is refused ---------------------------------------
    let unsigned_zip = bundle(&root, "unsigned-ext", "1.0.0");

    let err = registry.install_zip(&unsigned_zip).unwrap_err();

    assert!(
        format!("{err}").contains("unsigned"),
        "expected an unsigned rejection, got: {err}"
    );
    assert!(!root.join("ext").join("unsigned-ext").exists());

    // --- tampered bundle is refused ---------------------------------------
    let tampered_src = scaffold(&root.join("tampered"), "tampered-ext", "Tampered").unwrap();
    let files = read_dir_files(&tampered_src).unwrap();
    let signature = sign_bundle(&files, &keypair);

    std::fs::write(
        tampered_src.join(incipit::extensions::SIG_FILE),
        serde_json::to_vec_pretty(&signature).unwrap(),
    )
    .unwrap();

    // Change a file after signing.
    std::fs::write(tampered_src.join("README.md"), "swapped contents\n").unwrap();

    let tampered_zip = zip_dir(&tampered_src, &root, "tampered.zip");

    let err = registry.install_zip(&tampered_zip).unwrap_err();

    assert!(
        format!("{err}").contains("do not match"),
        "expected a digest mismatch, got: {err}"
    );

    std::fs::remove_dir_all(&root).unwrap();
}

fn zip_dir(src: &PathBuf, root: &PathBuf, name: &str) -> PathBuf {
    let zip_path = root.join(name);
    let file = std::fs::File::create(&zip_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);

    for entry in walk(src) {
        let rel = entry.strip_prefix(src).unwrap().to_string_lossy().to_string();
        let data = std::fs::read(&entry).unwrap();

        zip.start_file(rel, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }

    zip.finish().unwrap();

    zip_path
}
