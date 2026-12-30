# maimai-PDF-Editer

**専用 GPU のない一般的な Windows PC でも、CPU だけで日本語 OCR が使える軽量な PDF エディターです。**

スキャンした納品書や取扱説明書から日本語を読み取り、品番や商品名で検索できる PDF にできます。文字認識はお使いの PC 内で完結するため、文書をクラウドに送る必要はありません。

PDF の内容をほかの資料に活用したいときは、用途に合わせて書き出せます。

- **HTML** なら、元のレイアウトに近い形でブラウザーで読めます。
- **PPTX** なら、PowerPoint で文章を書き換えたり、図を動かしたりできます。

Windows x64 対応。PDFium と 2 種類の日本語 OCR モデルを 1 個の EXE に内蔵し、PDF の閲覧、編集、変換、印刷に対応しています。

## v0.1.22 を試す

GitHub の **Releases** から `maimai-PDF-Editer-v0.1.22-windows-x64.zip` をダウンロードし、展開して `maimai-PDF-Editer.exe` を起動します。

[操作ガイド（PDF・全8ページ）](manual/manual.pdf) ｜ [デモ用の納品書（画像PDF）](manual/demo.pdf) ｜ [全スクリーンショット](manual/shots/)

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
| スキャン原稿を読む | 「OCR」で現在のページ、指定範囲、全ページのいずれかを選びます |
| 元の配置に近い形で書き出す | 「変換」の HTML を選びます。再編集には PPTX、文字の抽出には TXT を選べます |
| 保存する | 「別名で保存」で新しい PDF を作成します |
| 操作方法を確認する | `F1` |

文書の権限によって利用できる機能が変わります。印刷専用の変更は印刷完了、キャンセル、文書を閉じたときに破棄します。原本を残すには、保存時に別のファイル名を指定してください。

## OCR

初期値は「標準（PP-OCRv6 small）」です。伝票や取扱説明書には「追加学習版（mixed-v1）」も試せます。2 つのモデルは検出と向き判定を共有します。認識結果と座標は文書を開いている間だけメモリに保持します。数値や固有名詞は原稿と照合してください。

[mixed-v1 の学習内容と評価](models/mixed-v1/README.md) に、文字辞書の例、変更内容、既知の制約をまとめています。学習用の画像や転記データは含まれていません。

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
