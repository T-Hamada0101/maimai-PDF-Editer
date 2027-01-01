# 技術構成とビルド

PDF の処理と OCR は **Rust** 製のワーカーが担当し、操作画面は **WebView2** で表示します。Darkline 本体、専用 GPU、PowerPoint は不要です。

**通常のビルド・実行・日本語 OCR に Python は不要です。**（Python は大量ページ・印刷権限の検証用 PDF 生成や、OCR 保存結果の回帰テストのみで使用します。）

## PDF 処理・OCR 関連

| 処理 | 採用したライブラリ・モデル | ライセンス |
|---|---|---|
| PDF の表示・編集・保存 | [PDFium](https://pdfium.googlesource.com/pdfium/) chromium/8196 を静的リンク | BSD-3-Clause、[関連部品の通知](assets/PDFIUM-NOTICES.txt) |
| OCR 処理 | [reader-ocr](vendor/reader-ocr/UPSTREAM.md) 0.1.0（Darkline v1.5.17 由来、Paddle 機能のみ） | MIT を選択 |
| ONNX モデルの推論 | RTen / rten-tensor 0.28.0 | MIT または Apache-2.0 |
| 原稿の向き判定 | [PP-LCNet_x1_0_doc_ori](https://huggingface.co/PaddlePaddle/PP-LCNet_x1_0_doc_ori_onnx) | Apache-2.0 |
| 文字領域の検出 | [PP-OCRv6_small_det](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx) | Apache-2.0 |
| 文字認識（標準） | [PP-OCRv6_small_rec](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx) | Apache-2.0 |
| 文字認識（追加学習版） | [mixed-v1](models/mixed-v1/README.md)（標準の認識モデルを伝票・取扱説明書向けに調整） | Apache-2.0、[変更通知](assets/MIXED-NOTICE.txt) |

## 画面表示・画像処理・ファイル変換

[HTML 出力](src/export_html.rs) では紙面の見た目を保つ画像と検索・選択用の文字を 1 ファイルにまとめ、[PPTX 出力](src/export_pptx.rs) では文字や図の位置からスライドの XML を組み立てて ZIP 化しています。

| 用途 | ライブラリとバージョン | ライセンス |
|---|---|---|
| 操作画面（HTML/CSS/JS）と Rust の連携 | webview2-com 0.39.1 | MIT（Rust バインディング） |
| Windows API、印刷、ファイル選択 | windows / windows-core 0.62.2、windows-sys 0.61.2 | MIT または Apache-2.0 |
| PNG・JPEG の処理 | image 0.25.10、png 0.18.1 | MIT または Apache-2.0 |
| フォント解析・必要な字形の抽出 | ttf-parser 0.25.1、subsetter 0.2.6 | MIT または Apache-2.0 |
| 文字の正規化 | unicode-normalization 0.1.26 | MIT または Apache-2.0 に加え Unicode-3.0 |
| URL・国際化ドメイン・文字種・登録ドメインの判定 | url 2.5.9、idna 1.1.0、unicode-script 0.5.9、psl 2.1.284 | MIT または Apache-2.0 |
| PPTX・DOCX・XLSX の作成 | zip 9.10.1 | MIT |
| データ変換・画面との通信 | serde 1.0.230、serde_json 1.0.157、base64 0.22.1 | MIT または Apache-2.0 |
| エラー処理・ハッシュ計算 | anyhow 1.0.105、sha2 0.11.3 | MIT または Apache-2.0 |
| ビルド時の Windows リソース・ONNX メタデータ処理 | embed-resource 3.0.12、rten-onnx 0.28.0 | 前者は MIT、後者は MIT または Apache-2.0 |

> 直接依存は [Cargo.toml](Cargo.toml)、間接依存を含む固定バージョンは [Cargo.lock](Cargo.lock)、Windows x64 向けライセンス全文は [Rust 依存ライブラリ一覧](assets/RUST-NOTICES.txt) を参照してください。

---

## ソースからビルドする

### 必要な環境

- Windows x64 / PowerShell 7
- Rust MSVC 1.99.1 以降（`-Check` を使う場合は `rustfmt` と `Clippy` も必要）
- Visual Studio の C++ ビルドツール、Windows SDK

### ビルド手順

```powershell
.\build.ps1 -Check
.\out-maimai\maimai-PDF-Editer.exe
```

- [reader-ocr の固定版](vendor/reader-ocr/UPSTREAM.md) と標準 OCR モデルをソースに同梱し、ビルド時に SHA-256 を照合します（Darkline への接続や実行時のモデル取得はありません）。
- 初回のみ [PDFium の静的ライブラリ](https://github.com/kernoeb/pdfium-static/releases/tag/chromium/8196) と Cargo の依存を取得します。取得済みの環境では `.\build.ps1 -Offline -Check` でオフライン再ビルドが可能です。

### モデル指定・派生版のビルド

- **モデル指定**：`-Standard` に検出・認識・向き判定の 3 フォルダーを含むディレクトリ、`-Mixed` に `inference.onnx` と `inference.yml` を含むディレクトリを指定できます（ビルド時に SHA-256 を照合）。
- **派生版（ブランド変更）**：[製品設定](brands/maimai.json) を `brands/example.json` として複製し、製品名・EXE 名・アプリ ID・設定用フォルダーを変更して `.\build.ps1 -Brand example` を実行します。画面・ウィンドウ・Windows のファイル情報に反映されます（※本体のライセンスと著作権表示は維持してください）。
