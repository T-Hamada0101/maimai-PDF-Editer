# maimai-PDF-Editer

> 軽量・高速・セキュリティ重視のOCR機能付きPDFエディター\
> PDFの隔離処理、偽装リンク検出、ローカルAI-OCRを搭載。**MCP対応**。

**[Windows x64 版をダウンロード](https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/latest)** ｜ [MCP の設定と全33ツール](MCP.md) ｜ [接続設定例](mcp.example.json)

## 主な特長

- **MCP 対応（AI 連携）**　編集中のタブを AI と共有し、本文検索、OCR 結果の訂正、文字・画像・ページの編集を依頼できます。
- **ローカル AI-OCR**　標準と伝票用の日本語モデルを内蔵。CPU だけでスキャン原稿を認識し、品番や金額で検索できる PDF にします。
- **HTML 変換**　紙面のレイアウトを保ち、ブラウザーで文字を検索・選択できる HTML ファイルにまとめます。
- **PPTX 変換（簡易版）**　編集用スライドでは、横書きの本文を行ごとのテキストボックスに、切り出せた図を画像に変換します。書体や字間が変わる場合があります。変換時に PowerPoint は不要です。
- **セキュリティ対策**
  - Windows の隔離環境（AppContainer）で PDF を処理
  - PDF 内の JavaScript は実行しない
  - 開く前に形式を簡易検査し、必要に応じて詳細検査を提案
  - 表示 URL とリンク先の不一致・類似文字の混在を警告
  - 検査時の通信なし。外部リンクは確認後のみ起動

![納品書の原稿とOCRで読み取った伝票番号を照合する画面](manual/shots/line.png)

<details>
<summary>MCP連携・ファイル変換・ページ編集の画面を見る</summary>

![MCPでAIに共有する内容と操作権限の設定画面](manual/shots/mcp-permissions.png)

![HTML・PowerPoint・テキストへの変換設定画面](manual/shots/convert.png)

![ページの回転・抽出・並べ替えを行う画面](manual/shots/pages.png)

</details>

## 動作環境

Windows x64 と Microsoft Edge WebView2 ランタイムが必要です。PDF の処理エンジンと OCR モデルは 1 個の EXE に内蔵しています。専用 GPU、Office、Node.js、npm、Python は不要です。

編集・変換・OCR・検査は PC 内で行います。更新確認や外部リンクを開くときは既定のブラウザーが通信します。WebView2 の更新・診断でも通信が発生する場合があります。MCP 連携は任意で、共有を許可した本文や画像は接続先の AI サービスに送信される場合があります。

## 詳細資料

- [日本語 OCR のモデル・認識結果・透明文字の保存](OCR.md)
- [PDF の簡易検査・偽装リンクの検出と制限](SECURITY.md#メール添付-pdf-とリンクの安全確認)
- [操作ガイド（PDF）](manual/manual.pdf) ｜ [デモ納品書](manual/demo.pdf) ｜ [画面例](manual/shots/)
- [技術構成・使用ライブラリ・ビルド方法](BUILD.md)

## ライセンス

アプリ本体は [MIT License](LICENSE) です。`Copyright (c) 2026 maimai`

OCR モデル、PDFium、reader-ocr および依存ライブラリには、それぞれのライセンスが適用されます。アプリ内の **「メニュー」→「バージョン情報」→「ライセンス全文を表示」** からオフラインで確認できます。

- [モデルの変更通知](assets/MIXED-NOTICE.txt) ／ [配布元の通知](models/mixed-v1/NOTICE.txt) ／ [Apache License 2.0](models/mixed-v1/LICENSE)
- [PDFium とネイティブライブラリ](assets/PDFIUM-NOTICES.txt) ／ [reader-ocr](vendor/reader-ocr/LICENSE-MIT) ／ [Rust 依存ライブラリ](assets/RUST-NOTICES.txt)
