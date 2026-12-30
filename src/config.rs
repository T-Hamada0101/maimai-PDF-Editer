use std::path::PathBuf;

pub const TITLE: &str = env!("PRODUCT_NAME");
pub const ORIGINAL: &str = env!("PRODUCT_ORIGINAL");
pub const COPYRIGHT: &str = env!("PRODUCT_COPYRIGHT");
pub const WINDOW_CLASS: &str = concat!(env!("PRODUCT_APP_ID"), ".Rust.Window");
pub const RENDER_PROFILE: &str = concat!(env!("PRODUCT_APP_ID"), ".Render");

pub fn profile() -> PathBuf {
    #[cfg(feature = "ui-test")]
    if let Some(path) = std::env::var_os("PDF_EDITOR_TEST_PROFILE") {
        return PathBuf::from(path);
    }
    let local =
        std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| std::env::temp_dir().into_os_string());
    PathBuf::from(local).join(env!("PRODUCT_PROFILE"))
}

// Load full texts only on demand. The host application's license does not
// replace the licenses for the embedded models, runtimes or libraries.
pub fn notices() -> [String; 3] {
    let app = include_str!("../LICENSE");
    let common = include_str!("../assets/PDFIUM-NOTICES.txt");
    let crates = include_str!("../assets/RUST-NOTICES.txt");
    let mit = include_str!("../vendor/reader-ocr/LICENSE-MIT");
    let apache = include_str!("../models/standard/LICENSE");
    let paddle = include_str!("../models/standard/NOTICE.txt");
    let mixed = include_str!("../assets/MIXED-NOTICE.txt");
    [
        format!("{ORIGINAL} 本体\n\n{app}"),
        format!(
            "PaddleOCR / PP-OCRv6 small / PP-LCNet\nhttps://github.com/PaddlePaddle/PaddleOCR\n\
             使用モデルは PP-OCRv6_small_det、PP-OCRv6_small_rec（文字辞書を含む）、PP-LCNet_x1_0_doc_ori です。\n\n\
             追加学習版（mixed-v1）の変更内容\n\
             PP-OCRv6_small_rec を基に、伝票・取扱説明書向けに最終認識層を追加学習し、\
             文字辞書を日本語・英語用に絞り、重みを INT8 に量子化しました。\n{mixed}\n\n\
             以下は配布元の NOTICE.txt 全文です。記載中の tiny、Arabic、FP16 版は同梱していません。\n\n\
             {paddle}\n\n{apache}"
        ),
        format!(
            "PDFium 本体（BSD 3-Clause）と関連ライブラリ\n{common}\n\n\
             reader-ocr (Darkline v1.5.17, Paddle backend only)\nhttps://github.com/anomalyco/darkline\n{mit}\n\n\
             RTen（ONNX 推論エンジン）\nhttps://github.com/robertknight/rten\n\n\
             Rust 標準ライブラリ\nhttps://www.rust-lang.org/policies/licenses/\n\n\
             Apache License 2.0（RTen、Rust 標準ライブラリ）\n{apache}\n\n{crates}"
        ),
    ]
}

#[test]
fn separates_application_model_and_dependency_licenses() {
    let [app, models, dependencies] = notices();
    assert!(app.contains(include_str!("../LICENSE")) && app.contains(COPYRIGHT));
    assert!(models.contains(include_str!("../assets/MIXED-NOTICE.txt")));
    assert!(models.contains(include_str!("../models/standard/NOTICE.txt")));
    assert!(models.contains(include_str!("../models/standard/LICENSE")));
    assert!(dependencies.contains(include_str!("../vendor/reader-ocr/LICENSE-MIT")));
    assert!(dependencies.contains(include_str!("../assets/PDFIUM-NOTICES.txt")));
    assert!(dependencies.contains(include_str!("../assets/RUST-NOTICES.txt")));
}
