# maimai-PDF-Editer

**会社で気兼ねなく使える、Windows 専用の軽量 PDF エディター（MCP 対応）です。**

某 Acro\*\* Reader が重い・ウザい・あれすぎる問題、自分で作って解決しました。  
PDF の処理エンジンも日本語 OCR モデル 2 種類も、1 個の EXE に全部入り。まずは気軽に落として使ってみてください。

**[Windows x64 版をダウンロード（v0.2.2）](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/download/v0.2.2/maimai-PDF-Editer-v0.2.2-windows-x64.zip)** ｜ [最新版を確認（GitHub Releases）](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/latest) ｜ [MCP 設定・全33ツール](MCP.md)

> インストーラー不要の ZIP 形式です。展開してフォルダー内の `maimai-PDF-Editer.exe` を起動するだけで使えます。

## 主な特長

- **CPU だけで日本語 OCR**：専用 GPU は不要。標準モデルと伝票向けモデルの 2 種類を内蔵しています。
- **AI 連携（MCP 対応）**：AI から PDF の本文検索、日本語 OCR、認識結果の訂正、文字・画像・ページの編集、別名保存ができます。
- **パワポ（PPTX）・HTML・TXT に書き出し**：PowerPoint が入っていない PC でもそのまま変換できます。
- **そこそこセキュア**：PDF の編集・変換・OCR は PC 内で処理し、PDF に埋め込まれた JavaScript は実行しません。更新確認は「アップデートを確認」を押したときだけ、既定のブラウザーで GitHub を開きます。
- **Node.js・npm・Python 不要**：配布版は Windows x64 と Microsoft Edge WebView2 ランタイムがあれば使えます。

> WebView2 の更新・診断や、MCP で連携する AI サービスでは、別途通信が発生する場合があります。

---

## まずは試してみる（v0.2.2）

ZIP を展開して `maimai-PDF-Editer.exe` を起動し、同梱のデモ納品書で OCR を体験できます。

[操作ガイド（PDF・全9ページ）](manual/manual.pdf) ｜ [デモ用の納品書（画像PDF）](manual/demo.pdf) ｜ [全スクリーンショット](manual/shots/)

![伝票番号の認識結果と原稿を照合する画面](manual/shots/line.png)

1. 同梱の `manual/demo.pdf` を開き、**「OCR」→「このページを認識」** を押します。
2. 一覧で伝票番号 `SK-261015-03` と税込金額 `12,960 円` を確認します。
3. **「検索用の文字を反映」** を押して別名で保存します。保存した PDF を開き直し、`Ctrl+F` で「果樹園」を検索してみてください。

> 画面は架空の納品書を標準モデルで読み取った結果です。HTML 版の取扱説明書は、ZIP 展開後の `manual/index.html` を開くとオフラインで読めます。

<details>
<summary>変換画面とページ編集画面のスクリーンショットを見る</summary>

![HTML・PPTX・TXT の書き出し設定](manual/shots/convert.png)

![ページの回転・抽出・並べ替え](manual/shots/pages.png)

</details>

---

## 基本操作

`maimai-PDF-Editer.exe` を起動し、PDF をドラッグ＆ドロップして開きます（複数の PDF はタブで切り替え）。  
動作には Windows x64 と **Microsoft Edge WebView2 ランタイム** が必要です。日本語テキストの挿入にはメイリオや游ゴシックなどのフォントを使用します。

| したいこと | 操作 |
|---|---|
| 別の PDF を開く | `Ctrl+O` またはドラッグ＆ドロップ |
| 文字を探す | `Ctrl+F`（OCR で認識した文字も検索できます） |
| 写真や図を選ぶ | 「画像編集」で「画像」「図・イラスト」「全オブジェクト」を切り替え |
| 紙面の一部をコピー・OCR する | 「図・イラスト」または「全オブジェクト」で「範囲を指定」を押してドラッグ（`Esc` で個別選択に戻る） |
| スキャン原稿を読む | 「OCR」で現在のページ、指定範囲、全ページのいずれかを選択 |
| 別形式で書き出す | 「変換」から選択（元の配置重視は HTML、再編集は PPTX、文字抽出は TXT） |
| 保存する | 「別名で保存」で新しい PDF を作成 |
| 操作方法を確認する | `F1` |

- 文書の権限によって利用できる機能が変わります。
- 印刷専用の変更は、印刷完了・キャンセル・文書を閉じたタイミングで破棄されます。
- 原本を残すには、保存時に別のファイル名を指定してください。

### アップデートの確認方法

**「メニュー」→「バージョン情報」→「アップデートを確認」** で、既定のブラウザーに GitHub の最新リリースを表示できます。ページが開かない場合は、アプリに表示された URL を `Ctrl+C` でコピーしてブラウザーに貼り付けてください。

[バージョン情報の画面](manual/shots/about.png) ｜ [URL の表示例](manual/shots/release.png)

> アプリ側での自動更新チェックや自動インストールは行いません（WebView2 ランタイムの更新・診断通信は別です）。新しい版を使うときは、最新の Windows x64 版 ZIP を別フォルダーに展開して起動してください。

---

## AI 連携（MCP 対応）

同じ EXE をそのまま起動すると単体の PDF エディター、`--mcp` を付けて起動するとローカルの **MCP（Model Context Protocol）サーバー** として動作します。

- **編集中の PDF を AI と共有する**：対象のタブで **「メニュー」→「AI 連携（MCP）」** を選びます。共有タブの変更履歴や検索にも対応しています。
- **詳細ドキュメント**：[MCP の設定方法と全33ツール](MCP.md) ｜ [接続設定例](mcp.example.json)

> AI 連携は任意機能です。連携を許可した本文や画像は、接続先の AI サービスに送信される場合があります。

---

## 日本語 OCR の仕組みと仕様

### 選べる 2 つのモデル

| モデル | 特徴 |
|---|---|
| **標準（PP-OCRv6 small）**（初期値） | 汎用的な日本語ドキュメント向け |
| **伝票用 追加学習版（mixed-v1）** | 伝票や取扱説明書向けに標準モデルを調整（[学習内容と評価](models/mixed-v1/README.md)） |

- 2 つのモデルは文字領域の検出と向き判定を共有します。
- 認識結果と座標は文書を開いている間だけメモリに保持します。数値や固有名詞は必ず原稿と照合してください。
- リポジトリに学習用の画像や転記データは含まれていません。

### 画面上の枠線と透明文字の見方

- **青い実線**：PDF に表示文字がある箇所
- **一覧の「透明」表示**：既に透明文字がある箇所（過去の OCR 結果を含みますが、文字ごとの作成履歴は記録していません）
- **緑の点線**：信頼度 90% 以上の新規認識結果

既存の表示文字や透明文字がある箇所には、文字を重ねて追加しません。

### 検索用テキストの保存と自動 OCR

- **「OCR」→「保存時に透明文字を追加」** が既定でオンになっています。`Ctrl+S` で「追加して保存」を選ぶか、閉じるときに「別名で保存」を選んでください。
- 認識済みの部分のうち、既存の PDF 文字と重ならない箇所だけに検索用の透明文字を追加します。
- 自動 OCR だけを行ったときの保存確認は **「メニュー」→「自動OCRだけでも保存を確認」** で切り替えられます。
- 保存した PDF を開き直したときの動作：
  - **ページ全体の処理が完了したページ**：自動 OCR を省略し、PDF 内の文字をそのまま検索できます（手動で「このページを認識」することも可能）。
  - **範囲指定で一部だけ保存したページ／紙面を編集したページ**：再び認識対象になります。

### 編集・再認識時の細かい仕様

- **部分補完と保留**：番号の一部だけに既存文字がある場合でも、不足している部分だけを追加します。既存文字との境界が確認できない部分や、文字間隔が狭く不足位置が分からない単語は保留し、ページの完了記録は付けません。
- **ユーザー判断の保持**：全面 OCR で空欄にして保存した行、範囲 OCR の空欄保存、手動回転は次回以降も維持されます。別ページの編集を取り消す・やり直す操作をしても、認識範囲の指定やクリアした除外設定は維持されます。先にテキストを書き出した場合も、閲覧に戻ると自動 OCR が認識結果を再利用します。
- **クリア・分割・編集との連携**：
  - 手動で再認識して新しく見つかった文字も検索対象になります。保存済みページの手動認識をクリアすると、その認識で増えた検索結果も消えます（PDF に保存済みの文字は残ります）。
  - 認識範囲を指定したページや認識結果をクリアしたページを分割すると、分割先の両ページを自動保存から除外します。
  - 切り抜き・分割の境界をまたぐ文字の削除、置換、一括置換にも対応しています。

---

## 技術構成・使用ライブラリとモデル

PDF の処理と OCR は **Rust** 製のワーカーが担当し、操作画面は **WebView2** で表示します。Darkline 本体、専用 GPU、PowerPoint は不要です。  
**通常のビルド・実行・日本語 OCR に Python は不要です。**（Python は大量ページ・印刷権限の検証用 PDF 生成や、OCR 保存結果の回帰テストのみで使用します。）

### OCR の処理フロー

1. **PDFium** がページを画像に描画します。
2. **reader-ocr** が「ページの向き → 文字の位置 → 文字列」の順に処理します（推論は **RTen** が CPU 上で実行）。
3. 読み取った文字と位置を画面に表示し、「検索用の文字を反映」で検索可能な文字を PDF に追加します。

### PDF 処理・OCR 関連

| 処理 | 採用したライブラリ・モデル | ライセンス |
|---|---|---|
| PDF の表示・編集・保存 | [PDFium](https://pdfium.googlesource.com/pdfium/) chromium/8196 を静的リンク | BSD-3-Clause、[関連部品の通知](assets/PDFIUM-NOTICES.txt) |
| OCR 処理 | [reader-ocr](vendor/reader-ocr/UPSTREAM.md) 0.1.0（Darkline v1.5.17 由来、Paddle 機能のみ） | MIT を選択 |
| ONNX モデルの推論 | RTen / rten-tensor 0.28.0 | MIT または Apache-2.0 |
| 原稿の向き判定 | [PP-LCNet_x1_0_doc_ori](https://huggingface.co/PaddlePaddle/PP-LCNet_x1_0_doc_ori_onnx) | Apache-2.0 |
| 文字領域の検出 | [PP-OCRv6_small_det](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx) | Apache-2.0 |
| 文字認識（標準） | [PP-OCRv6_small_rec](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx) | Apache-2.0 |
| 文字認識（追加学習版） | [mixed-v1](models/mixed-v1/README.md)（標準の認識モデルを伝票・取扱説明書向けに調整） | Apache-2.0、[変更通知](assets/MIXED-NOTICE.txt) |

### 画面表示・画像処理・ファイル変換

[HTML 出力](src/export_html.rs) では紙面の見た目を保つ画像と検索・選択用の文字を 1 ファイルにまとめ、[PPTX 出力](src/export_pptx.rs) では文字や図の位置からスライドの XML を組み立てて ZIP 化しています。

| 用途 | ライブラリとバージョン | ライセンス |
|---|---|---|
| 操作画面（HTML/CSS/JS）と Rust の連携 | webview2-com 0.39.1 | MIT（Rust バインディング） |
| Windows API、印刷、ファイル選択 | windows / windows-core 0.62.2、windows-sys 0.61.2 | MIT または Apache-2.0 |
| PNG・JPEG の処理 | image 0.25.10、png 0.18.1 | MIT または Apache-2.0 |
| フォント解析・必要な字形の抽出 | ttf-parser 0.25.1、subsetter 0.2.6 | MIT または Apache-2.0 |
| 文字の正規化 | unicode-normalization 0.1.26 | MIT または Apache-2.0 に加え Unicode-3.0 |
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

---

## ライセンス

アプリ本体は [MIT License](LICENSE) です。`Copyright (c) 2026 maimai`

OCR モデル、PDFium、reader-ocr および依存ライブラリには、それぞれのライセンスが適用されます。アプリ内の **「メニュー」→「バージョン情報」→「ライセンス全文を表示」** からオフラインで確認できます。

- [モデルの変更通知](assets/MIXED-NOTICE.txt) ／ [配布元の通知](models/mixed-v1/NOTICE.txt) ／ [Apache License 2.0](models/mixed-v1/LICENSE)
- [PDFium とネイティブライブラリ](assets/PDFIUM-NOTICES.txt) ／ [reader-ocr](vendor/reader-ocr/LICENSE-MIT) ／ [Rust 依存ライブラリ](assets/RUST-NOTICES.txt)
