# maimai-PDF-Editer（MCP対応）

**MCP（Model Context Protocol）対応。** AI から PDF の本文検索、日本語 OCR、認識結果の訂正、文字・画像・ページの編集、別名保存ができます。

同じ EXE を通常起動すると単体の PDF エディター、`--mcp` で起動するとローカルの MCP サーバーとして使えます。編集中の PDF を AI と共有する場合は、対象のタブで「メニュー」→「AI 連携（MCP）」を選びます。

**[MCP の設定方法と全33ツール](MCP.md) ｜ [接続設定例](mcp.example.json)**

AI 連携は任意です。許可した本文や画像は、接続先の AI サービスに送信される場合があります。

## PDF エディターの特長

**会社で気兼ねなく使える、Windows 専用の軽量 PDF エディターです。**

某 Acro\*\* Reader が重い・ウザい・あれすぎる問題、自分で作って解決しました。

- **CPU だけで日本語 OCR。** 専用 GPU はいりません。
- **パワポ（PPTX）・HTML・TXT に書き出せます。**
- **ローカル処理。** PDF の編集・変換・OCR は PC 内で実行し、PDF 内の JavaScript は実行しません。

PDF の処理エンジンも日本語 OCR モデル 2 種類も、1 個の EXE に全部入り。まずは気軽に落として使ってみてください。

**インストーラー不要のZIP形式です。** ダウンロードした ZIP を展開し、フォルダー内の maimai-PDF-Editer.exe を起動してください。

**[Windows x64 版をダウンロード](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/download/v0.2.2/maimai-PDF-Editer-v0.2.2-windows-x64.zip)** ｜ [最新版を確認（GitHub Releases）](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/latest)

### アップデートの確認方法

**v0.1.23 から「メニュー」→「バージョン情報」→「アップデートを確認」** で、既定のブラウザーに GitHub の最新リリースを表示できます。ページが開かないときは、アプリに表示された URL を `Ctrl+C` でコピーし、ブラウザーのアドレスバーに貼り付けてください。

[バージョン情報の画面](manual/shots/about.png) ｜ [URL の表示例](manual/shots/release.png)

アプリは自動で更新を確認したり、インストールしたりしません。新しい版を使うには、Windows x64 版の ZIP をダウンロードし、別のフォルダーに展開して EXE を起動してください。WebView2 ランタイムの更新・診断通信は別です。

## v0.2.2 を試す

GitHub の [Releases](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/tag/v0.2.2) から `maimai-PDF-Editer-v0.2.2-windows-x64.zip` をダウンロードし、展開して `maimai-PDF-Editer.exe` を起動します。

[操作ガイド（PDF・全9ページ）](manual/manual.pdf) ｜ [デモ用の納品書（画像PDF）](manual/demo.pdf) ｜ [全スクリーンショット](manual/shots/)

![伝票番号の認識結果と原稿を照合する画面](manual/shots/line.png)

1. 同梱の `manual/demo.pdf` を開き、「OCR」→「このページを認識」を押します。
2. 一覧で伝票番号 `SK-261015-03` と税込金額 `12,960 円` を確認します。
3. 「検索用の文字を反映」を押し、別名で保存します。保存したPDFを開き直し、`Ctrl+F` で「果樹園」を検索してみてください。

画面は架空の納品書を標準モデルで読み取った結果です。HTML 版の取扱説明書は、ZIP を展開して `manual/index.html` を開くとオフラインで読めます。

<details>
<summary>変換画面とページ編集画面を見る</summary>

![HTML・PPTX・TXT の書き出し設定](manual/shots/convert.png)

![ページの回転・抽出・並べ替え](manual/shots/pages.png)

</details>

## 使い始める

`maimai-PDF-Editer.exe` を起動し、PDF をドロップします。複数の PDF はタブで切り替えます。Windows の Microsoft Edge WebView2 ランタイムが必要です。日本語の文字を挿入するときはメイリオや游ゴシックなどのフォントを使います。

| したいこと | 操作 |
|---|---|
| 別の PDF を開く | `Ctrl+O` またはドロップ |
| 文字を探す | `Ctrl+F`。OCR で認識した文字も検索できます |
| 写真や図を選ぶ | 「画像編集」で「画像」「図・イラスト」「全オブジェクト」を切り替えます |
| 紙面の一部をコピー・OCR する | 「図・イラスト」または「全オブジェクト」で「範囲を指定」を押し、紙面をドラッグします。Esc で個別選択に戻ります |
| スキャン原稿を読む | 「OCR」で現在のページ、指定範囲、全ページのいずれかを選びます |
| 元の配置に近い形で書き出す | 「変換」の HTML を選びます。再編集には PPTX、文字の抽出には TXT を選べます |
| 保存する | 「別名で保存」で新しい PDF を作成します |
| 操作方法を確認する | `F1` |

文書の権限によって利用できる機能が変わります。印刷専用の変更は印刷完了、キャンセル、文書を閉じたときに破棄します。原本を残すには、保存時に別のファイル名を指定してください。

## OCR

**v0.2.2** では「伝票用 追加学習版（mixed-v1）」を選べます。範囲OCRの空欄保存、手動回転の保持、検索と共有タブの変更履歴を改善しました。

**v0.2.1** では、全面OCRで空欄にした行を除いて保存すると、次回の自動OCRでもその判断を維持します。先にテキストを書き出した場合も、閲覧に戻ると自動OCRが認識結果を再利用します。切り抜き・分割の境界をまたぐ文字の削除、置換、一括置換にも対応しました。

**v0.1.30 以降** は、認識範囲を指定したページや、認識結果をクリアしたページを分割すると、分割先の両ページを自動保存から除外します。文字の間隔が狭く、不足している文字の位置が分からない場合は、その単語を保留します。保存済みページの手動認識をクリアすると、その認識で増えた検索結果も消えます。PDF に保存済みの文字は残ります。

**v0.1.29 以降** は、PDF に表示文字がある箇所を青い実線で囲み、既に透明文字がある箇所には一覧に「透明」と表示します。どちらにも文字を重ねて追加しません。透明文字は過去の OCR 結果を含みますが、文字ごとの作成履歴は記録していません。青枠以外の緑の点線は信頼度 90% 以上の認識結果です。

初期値は「標準（PP-OCRv6 small）」です。伝票や取扱説明書には「追加学習版（mixed-v1）」も試せます。2 つのモデルは検出と向き判定を共有します。認識結果と座標は文書を開いている間だけメモリに保持します。数値や固有名詞は原稿と照合してください。

**v0.1.26 以降** は「OCR」→「保存時に透明文字を追加」が既定でオンです。`Ctrl+S` で「追加して保存」を選ぶか、閉じるときに「別名で保存」を選びます。認識済みの部分のうち、既存の PDF 文字と重ならない箇所だけに検索用の透明文字を追加します。自動認識だけのときの確認は「メニュー」→「自動OCRだけでも保存を確認」で切り替えられます。

保存した PDF を開き直すと、ページ全体の処理が終わったページは自動 OCR を省略し、PDF 内の文字を検索できます。範囲指定で一部だけ保存したページや、紙面を編集したページは再び認識します。保存済みのページでも「このページを認識」は使えます。

**v0.1.27 以降** は、番号の一部だけに文字がある場合も、不足している部分だけを追加します。既存文字との境界を確認できない部分は保留し、ページの完了記録は付けません。別のページの編集を取り消したり、やり直したりしても、指定した認識範囲やクリアした結果の除外は維持されます。手動で再認識して新しく見つかった文字も検索できます。

[mixed-v1 の学習内容と評価](models/mixed-v1/README.md) に、文字辞書の例、変更内容、既知の制約をまとめています。学習用の画像や転記データは含まれていません。

## 使用ライブラリと OCR モデル

PDF の処理と OCR は Rust で実装したワーカーが担当し、操作画面は WebView2 で表示します。利用時に必要なのは Windows x64 と Microsoft Edge WebView2 ランタイムです。Darkline 本体、専用 GPU は不要です。PPTX の書き出しにも PowerPoint は必要ありません。

**通常のビルド・実行・日本語 OCR に Python は不要です。** Python は大量ページと印刷権限の検証用 PDF の生成や、OCR の保存結果を確認する回帰テストで使います。

### PDF を開いてから文字を読み取るまで

1. **PDFium** がページを画像に描画します。
2. **reader-ocr** がページの向き、文字の位置、文字列の順に処理します。各モデルの推論は **RTen** が CPU 上で実行します。
3. 読み取った文字と位置を画面に表示します。原稿と照合して「検索用の文字を反映」を押すと、検索できる文字を PDF に追加できます。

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

[HTML 出力](src/export_html.rs) では、紙面の見た目を保つ画像と検索・選択用の文字を一つのファイルにまとめます。[PPTX 出力](src/export_pptx.rs) では、文字や図の位置からスライドの XML を組み立て、ZIP 形式にまとめます。

| 用途 | ライブラリとバージョン | ライセンス |
|---|---|---|
| HTML・CSS・JavaScript の操作画面と Rust の連携 | webview2-com 0.39.1 | MIT（Rust バインディング） |
| Windows API、印刷、ファイル選択 | windows / windows-core 0.62.2、windows-sys 0.61.2 | MIT または Apache-2.0 |
| PNG・JPEG の処理 | image 0.25.10、png 0.18.1 | MIT または Apache-2.0 |
| フォント解析・必要な字形の抽出 | ttf-parser 0.25.1、subsetter 0.2.6 | MIT または Apache-2.0 |
| 文字の正規化 | unicode-normalization 0.1.26 | MIT または Apache-2.0 に加え Unicode-3.0 |
| PPTX・DOCX・XLSX の作成 | zip 9.10.1 | MIT |
| データ変換・画面との通信 | serde 1.0.230、serde_json 1.0.157、base64 0.22.1 | MIT または Apache-2.0 |
| エラー処理・ハッシュ計算 | anyhow 1.0.105、sha2 0.11.3 | MIT または Apache-2.0 |
| ビルド時の Windows リソース・ONNX メタデータ処理 | embed-resource 3.0.12、rten-onnx 0.28.0 | 前者は MIT、後者は MIT または Apache-2.0 |

直接利用するライブラリは [Cargo.toml](Cargo.toml)、間接依存を含む固定バージョンは [Cargo.lock](Cargo.lock)、Windows x64 向けのライセンス全文は [Rust 依存ライブラリ一覧](assets/RUST-NOTICES.txt) で確認できます。

## ソースからビルドする

Windows x64、PowerShell 7、Rust MSVC 1.99.1 以降、Visual Studio の C++ ビルドツール、Windows SDK を用意します。`-Check` を使う場合は rustfmt と Clippy も必要です。

```powershell
.\build.ps1 -Check
.\out-maimai\maimai-PDF-Editer.exe
```

[reader-ocr の固定版](vendor/reader-ocr/UPSTREAM.md) と標準 OCR モデルをソースに同梱し、ビルド時に SHA-256 を照合します。Darkline への接続は不要です。初回は [PDFium の静的ライブラリ](https://github.com/kernoeb/pdfium-static/releases/tag/chromium/8196) と Cargo の依存を取得します。取得済みの環境では `.\build.ps1 -Offline -Check` で再ビルドできます。

`-Standard` は検出・認識・向き判定の 3 フォルダーを含むディレクトリ、`-Mixed` は `inference.onnx` と `inference.yml` を含むディレクトリを指定します。指定したモデルもビルド時に SHA-256 を照合します。実行時のモデル取得はありません。

派生版は [製品設定](brands/maimai.json) を `brands/example.json` として複製し、製品名、EXE の名前、アプリ ID、設定用フォルダーを変更して `.\build.ps1 -Brand example` を実行します。画面、ウィンドウ、Windows のファイル情報に設定が反映されます。本体のライセンスと著作権表示は維持してください。

## ライセンス

アプリ本体は [MIT License](LICENSE) です。Copyright (c) 2026 maimai

OCR モデル、PDFium、reader-ocr とその他の依存ライブラリには、それぞれのライセンスが適用されます。「メニュー」→「バージョン情報」→「ライセンス全文を表示」からオフラインで確認できます。

- [モデルの変更通知](assets/MIXED-NOTICE.txt) ／ [配布元の通知](models/mixed-v1/NOTICE.txt) ／ [Apache License 2.0](models/mixed-v1/LICENSE)
- [PDFium とネイティブライブラリ](assets/PDFIUM-NOTICES.txt) ／ [reader-ocr](vendor/reader-ocr/LICENSE-MIT) ／ [Rust 依存ライブラリ](assets/RUST-NOTICES.txt)
