use rten_onnx::onnx::{ModelProto, StringStringEntryProto};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::{env, fs};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Brand {
    name: String,
    executable: String,
    app_id: String,
    profile: String,
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 60
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn brand(id: &str) -> Brand {
    assert!(identifier(id), "Invalid brand ID");
    let file = format!("brands/{id}.json");
    println!("cargo:rerun-if-changed={file}");
    let b: Brand = serde_json::from_slice(&fs::read(file).expect("Missing brand file")).unwrap();
    // These values are substituted into HTML, an RC file, and the application manifest.
    assert!(!b.name.is_empty() && b.name.trim() == b.name && b.name.chars().count() <= 48);
    assert!(
        b.name
            .chars()
            .all(|c| c.is_alphanumeric() || " .-_・".contains(c))
    );
    assert!(identifier(&b.executable));
    assert!(b.app_id.len() <= 55 && b.app_id.split('.').all(identifier));
    assert!(b.profile.split('/').all(identifier));
    b
}

fn resources(output: &Path) {
    println!("cargo:rerun-if-env-changed=PDF_EDITOR_BRAND");
    let id = env::var("PDF_EDITOR_BRAND").unwrap_or_else(|_| "maimai".into());
    let product = brand(&id);
    let original = brand("maimai");
    if id != "maimai" {
        assert!(!product.app_id.eq_ignore_ascii_case(&original.app_id));
        assert!(!product.profile.eq_ignore_ascii_case(&original.profile));
        assert!(
            !product
                .executable
                .eq_ignore_ascii_case(&original.executable)
        );
    }
    let copyright = include_str!("LICENSE")
        .lines()
        .find(|s| s.starts_with("Copyright (c) "))
        .unwrap();
    assert!(!copyright.contains(['"', '\\', '\t', '\0']));
    for (key, value) in [
        ("PRODUCT_NAME", product.name.as_str()),
        ("PRODUCT_ORIGINAL", &original.name),
        ("PRODUCT_APP_ID", &product.app_id),
        ("PRODUCT_PROFILE", &product.profile),
        ("PRODUCT_COPYRIGHT", copyright),
    ] {
        println!("cargo:rustc-env={key}={value}");
    }
    println!("cargo:rerun-if-changed=assets/app.ico");
    let version = env!("CARGO_PKG_VERSION");
    let manifest = include_str!("assets/app.manifest")
        .replace("@APP_ID@", &product.app_id)
        .replace("@VERSION@", &format!("{version}.0"));
    let path = output.join("app.manifest");
    fs::write(&path, manifest).unwrap();
    let source = include_str!("assets/app.rc")
        .replace("@NAME@", &product.name)
        .replace("@EXECUTABLE@", &product.executable)
        .replace("@COPYRIGHT@", copyright)
        .replace("@MANIFEST@", &path.to_str().unwrap().replace('\\', "/"));
    let rc = output.join("app.rc");
    fs::write(&rc, source).unwrap();
    let parts = format!("APP_VERSION={},0", version.replace('.', ","));
    let text = format!("APP_VERSION_STR=\"{version}.0\"");
    embed_resource::compile(rc, &[&parts[..], &text[..]])
        .manifest_required()
        .expect("Windows SDK resources");
}

fn input(path: &Path) -> (PathBuf, Vec<u8>) {
    let path = fs::canonicalize(path)
        .unwrap_or_else(|_| panic!("Missing {}. Run build.ps1 first.", path.display()));
    println!("cargo:rerun-if-changed={}", path.display());
    let data = fs::read(&path).unwrap();
    (path, data)
}

fn verify(path: &Path, data: &[u8], expected: &str) {
    let actual = Sha256::digest(data)
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect::<String>();
    assert_eq!(actual, expected, "Unverified asset: {}", path.display());
}

// Accept either the original pinned bytes or the exact annotated copy in the
// standalone source archive. Verify the original in both cases. Never change
// the shared input or add a second copy of the notice on a rebuild.
fn annotated_mixed(path: &Path, data: &[u8], sha: &str) -> Vec<u8> {
    let notice = include_str!("assets/MIXED-NOTICE.txt").trim();
    match path.extension().and_then(|s| s.to_str()) {
        Some("onnx") => {
            // Append a repeated protobuf field to preserve unknown fields and graph bytes.
            let key = "ocr.modifications";
            let entry = StringStringEntryProto {
                key: Some(key.into()),
                value: Some(notice.into()),
            };
            let metadata = ModelProto {
                metadata_props: vec![entry],
                ..Default::default()
            }
            .write_buf()
            .unwrap();
            let raw = data.strip_suffix(metadata.as_slice()).unwrap_or(data);
            verify(path, raw, sha);
            let annotated = [raw, &metadata].concat();
            let parsed = ModelProto::parse_buf(&annotated).unwrap();
            assert!(
                parsed.metadata_props.iter().any(|p| {
                    p.key.as_deref() == Some(key) && p.value.as_deref() == Some(notice)
                })
            );
            annotated
        }
        Some("yml") => {
            let comment = format!("# {notice}\n");
            let raw = data.strip_prefix(comment.as_bytes()).unwrap_or(data);
            verify(path, raw, sha);
            [comment.as_bytes(), raw].concat()
        }
        _ => panic!("Unexpected mixed-v1 asset: {}", path.display()),
    }
}

fn main() {
    const PDF_SHA: &str = "8c0436841454a637523c18d8d6408df7d317aad124e5d9238291f35b746d5684";
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    resources(&output);
    let (lib, data) = input(Path::new("target/pdfium/pdfium.lib"));
    verify(&lib, &data, PDF_SHA);
    println!(
        "cargo:rustc-link-search=native={}",
        lib.parent().unwrap().display()
    );
    println!("cargo:rustc-link-lib=static=pdfium");
    for name in ["user32", "gdi32", "advapi32", "ole32"] {
        println!("cargo:rustc-link-lib={name}");
    }
    for (key, folder, manifest, prefix, count) in [
        (
            "PDF_EDITOR_STANDARD",
            "models/standard",
            "assets/paddle-standard.sha256",
            "standard",
            6,
        ),
        (
            "PDF_EDITOR_MIXED",
            "models/mixed-v1",
            "assets/mixed-v1.sha256",
            "mixed",
            2,
        ),
    ] {
        println!("cargo:rerun-if-env-changed={key}");
        let root = env::var_os(key)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(folder));
        println!("cargo:rerun-if-changed={manifest}");
        let contents = fs::read_to_string(manifest).unwrap();
        assert_eq!(contents.lines().count(), count);
        for line in contents.lines() {
            let (sha, file) = line.split_once("  ").unwrap();
            assert!(
                Path::new(file)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            );
            let (path, data) = input(&root.join(file));
            let data = if prefix == "mixed" {
                annotated_mixed(&path, &data, sha)
            } else {
                verify(&path, &data, sha);
                data
            };
            let target = output.join(prefix).join(file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, &data).unwrap();
            assert!(fs::read(&target).unwrap() == data, "Bad copy of {file}");
        }
    }
}
