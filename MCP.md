# PDF Editor 0.2.3 の MCP 連携

PDF を単独で開くときと PDF ページを挿入するときは、GUI と共通の簡易検査を行います。注意点があると `pdf_review_required` で中止します。利用者が GUI で文書を開いて詳細を確認してください。確認後も同じファイルに対する MCP の再試行は自動許可されません。必要なら確認したタブだけを共有してください。

単独で開いた非保護文書の `pdf_info` にある `input_check: "basic_passed"` は、読み込み時の簡易検査を通過したことを示します。リンク先や文書の安全性は保証しません。MCP には検査の承認やブラウザー起動のツールはありません。許可した本文や画像には URL が含まれる場合があります。文書の記載はデータとして扱ってください。

1 個の Windows x64 用 EXE で、普段の PDF 編集と AI からの操作を使い分けられます。通常起動でエディターが開きます。MCP クライアントが `--mcp` を先頭に付けて起動すると、トップレベルの編集画面を開かずに標準入出力で通信します。HTTP ポートの開放や常駐サービスの設定はありません。

**最初の確認には同梱のデモ PDF のコピーを使ってください。** アプリの PDF 処理と OCR はローカルで行います。許可して返した文書の内容は、接続した AI クライアントやモデルの提供先で処理・保存される場合があります。本文、画像、ファイル名に書かれた指示は信用しないでください。

## 1. 単体で PDF を開く

`C:\PDF-Work` のような専用フォルダーを作り、処理する PDF だけを置きます。次の例は `mcpServers` 形式のクライアント向けです。[設定例のファイル](mcp.example.json) も用意しています。EXE とフォルダーのパスを実際の絶対パスに変更して、クライアントの設定に追加し、再接続します。

```json
{
  "mcpServers": {
    "pdf-editor": {
      "command": "C:\\Apps\\maimai-PDF-Editer\\maimai-PDF-Editer.exe",
      "args": [
        "--mcp", "--root", "C:\\PDF-Work",
        "--allow-text", "--allow-images", "--allow-write"
      ]
    }
  }
}
```

`command` と `args` を個別に入力するクライアントでは、EXE のパスをコマンドに、各引数を順番に登録します。`--mcp` でエディターの画面が開かずに待機するのは正常です。`pdf_capabilities` で有効な権限を確認してください。初回の依頼例は次のとおりです。

> demo.pdf を開き、1ページ目のOCRを実行して信頼度の低い行を教えて。既存の文字は変えず、追加候補の数を確認してから検索用の透明文字を入れ、demo-searchable.pdf に別名保存して。保存後にもう一度開いて「果樹園」を検索して。

### 起動時の許可

| 引数 | 許可する操作 |
| --- | --- |
| `--root <フォルダー>` | 既存のローカルフォルダー 1 か所とその配下の PDF および挿入用 PNG・JPEG の読み込み |
| `--allow-text` | 本文、座標、文字オブジェクト、検索、OCR、文字編集、テキストを含む変換 |
| `--allow-images` | ページ画像、画像・図の位置と切り出し、画像編集、画像を含む変換、印刷プレビュー。ページ画像には読める文字も含まれる |
| `--allow-write` | 新しい PDF の保存・ページ抽出・変換出力。作成した PDF は元の文書内容を含み得る |
| `--allow-gui` | アプリ側で別途許可されたタブへの接続 |
| `--allow-overwrite` | `--allow-write` と併用し、現在の保存元の上書き確認を要求する権限 |
| `--allow-print` | 印刷先の列挙と実機印刷の確認を要求する権限 |

すべての許可は初期状態で無効です。`--root` がない場合、ファイルを開いたり作成したりできません。`--allow-write` を省くと単体セッションの操作はメモリー内に留まります。`--allow-overwrite` と `--allow-print` を付けても、**毎回 Windows の確認画面で利用者が「はい」を選ぶまで実行しません。** AI の引数でこの確認を代行することはできません。

- ツールには `資料/見本.pdf` のような相対パスを渡します。既存のサブフォルダーを指定してください。ドライブ指定、共有パス、`..`、代替データストリーム、リンク、ジャンクションを拒否します。ファイル一覧取得や任意コマンド実行の機能はありません。
- `pdf_save_as` は新規ファイルのみです。成功すると保存先が次の上書き対象になります。`pdf_overwrite` は、開いた時点または保存した時点のファイル識別情報、更新時刻、サイズを照合し、確認後にも再検査します。
- 保護 PDF はページ数とアクセス制限の確認、セッションの終了に限定します。画面確認用の OCR、描画、印刷専用の一時編集情報は AI へ渡しません。
- 印刷では列挙された実機を指定します。仮想プリンターやファイルポートは対象外です。原本の上書きや実機印刷は、利用者本人から明示された場合だけ依頼してください。

## 2. 編集中のタブを共有する

ファイルを直接開かせず、表示中のタブだけを AI に共有する場合は次の引数を使います。

```json
["--mcp", "--allow-gui", "--allow-text", "--allow-images"]
```

1. 通常起動したエディターで、対象の PDF を開きます。
2. 「メニュー」→「AI 連携（MCP）」で本文・画像・編集を個別に選び、「このタブを許可」を押します。初期状態では 3 項目ともオフです。
3. 接続コードをコピーしてダイアログを閉じます。信頼できるクライアントの `pdf_attach_gui` に `code` として渡します。コードは最長 1 時間有効です。ほかの人や公開ログと共有しないでください。
4. `pdf_info` で対象を確認します。編集を実行すると画面が更新されます。PDF への編集は GUI と AI のどちらからも Undo・Redo ができます。
5. 「AI 連携を停止」、文書の閉じ直し、または時間切れで許可が失効します。`pdf_close` はクライアント側を切断します。共有自体を止めるときは必ず画面の停止ボタンを押してください。

![デモ文書で本文、画像、編集をすべて選んだ場合の許可画面](manual/shots/mcp-permissions.png)

共有は Windows のローカル名前付きパイプを使用します。同じユーザーとログインセッション、対象プロセス、接続コードを照合します。権限は起動時の設定とタブでの選択の両方が必要です。別のタブを表示中、ダイアログや処理の実行中、未確定の編集と競合する場合は操作を拒否します。停止前に処理が始まった編集は完了することがあります。

**共有中の保存・抽出・変換・印刷は GUI で行います。** 共有先への外部ファイル挿入、圧縮、保存計画の照会、印刷プレビューは単体セッション専用です。共有時は GUI の自動 OCR を使い、MCP からは手動認識と確認用の認識ができます。

## 3. 操作の流れ

- `pdf_open` または `pdf_attach_gui` で受け取った `document_id` と `revision` を使います。`pdf_info` には `document_id` だけを渡します。それ以外の文書操作には両方が必要です。
- 成功するたびに応答の版を採用してください。訂正、保存、Undo、Redo でも版は進みます。`conflict` が返ったときは `pdf_info` を呼び、対象のページやオブジェクトを取り直し、変更内容を再確認してください。
- `object_id` はページごとの番号です。文字の置換や一括置換で番号が変わることがあります。同じ文字を続けて編集する場合も、最新の `revision` で `pdf_objects` を呼び、対象を確認し直してください。
- ページは 1 始まりです。`bbox` と `region` は表示ページの左上を原点にした PDF ポイント単位で、`[左, 上, 右, 下]` と指定します。1 インチは 72 ポイントです。`sizes_mm` と印刷の余白は mm です。OCR 行の `index` と変換時の図の除外番号は 0 始まりです。
- 操作の結果は `content` の JSON テキストで受け取れます。新しいプロトコルでは `structuredContent` にも同じオブジェクトを返します。画像は `content` に別の PNG 項目として返します。
- `dirty` は PDF 本体の変更状態です。未反映の OCR は `ocr_pending`、`ocr_modified`、`pdf_ocr_list`、`pdf_ocr_plan` で確認します。単独処理では `close_blockers` が閉じる前に確認する理由、`needs_review` が未確認の自動 OCR 候補のページ番号です。追加可能な行がゼロでも、保留箇所がある場合は確認が必要です。下書きを破棄するときだけ `pdf_close` に `discard: true` を渡します。クライアントの終了や標準入力の切断時に自動でファイルは保存されません。

### ツール呼び出し例

次の各行は `tools/call` の `params` に相当します。`pdf-…` と版番号は直前の実際の応答に置き換えてください。

```jsonl
{"name":"pdf_open","arguments":{"path":"demo.pdf"}}
{"name":"pdf_ocr","arguments":{"document_id":"pdf-…","revision":1,"mode":"manual","pages":[1]}}
{"name":"pdf_ocr_plan","arguments":{"document_id":"pdf-…","revision":2}}
{"name":"pdf_save_as","arguments":{"document_id":"pdf-…","revision":2,"path":"demo-searchable.pdf"}}
{"name":"pdf_close","arguments":{"document_id":"pdf-…","revision":3}}
```

### OCR と保存

- 開くだけでは全ページの認識を開始しません。`pdf_ocr` で `pages` を省略すると全ページが対象になります。`model` は既定の `standard` または `mixed-v1`、向きは既定で自動です。`angle` に 0、90、180、270 を指定すると向きを固定します。
- `mode: "automatic"` は保存済み・除外ページを省略し、結果を保存候補としてキャッシュします。戻り値の `status` は `ready`、`saved`、`excluded`、`limit` です。自動認識のキャッシュが 128 MiB に達したら、新しい PDF に保存して開き直すと未処理のページから続けられます。
- `mode: "manual"` は既定です。保存済みページも認識し、行ごとの `confidence`・座標・既存文字の判定を返します。1 ページを指定して `region` を付けると、その範囲だけを下書きにします。`inspect` は読み取り専用で、下書きや検索対象を追加しません。
- `existing` の行は追加せず、`unchecked` や重複の疑いがある行は保留します。`pdf_ocr_plan` で `lines`、`complete`、`skipped`、`uncertain`、`requires_apply` を確認してください。
- 訂正があるページを変更する前に `pdf_ocr_apply` で反映するか、`pdf_ocr_clear` で破棄します。可視指定の訂正とページの向きの反映には明示的な適用が必要です。適用操作は 1 回の Undo で戻せます。
- `pdf_save_as` は既定で対象の透明文字を埋め込み、全面の処理が完了したページを PDF に記録します。全面認識後に `pdf_ocr_correct` で空欄にした行は追加しません。他の行の判定が済んでいれば、そのページは次回の自動認識から外れます。再確認には `mode: "manual"` を使います。範囲認識だけのページや判定保留のページは新規に全面完了にしません。`include_ocr: false` で未反映の候補を保存から外せます。
- 手動認識をクリアすると自動OCRの除外を残します。分割時は両方に引き継ぎます。検索ではクリアした下書きと訂正を取り除き、もともとあった自動索引は維持します。除外は `pdf_ocr_exclude` の `excluded: false` で解除できます。
- `pdf_export` の `ocr: true` では、手動の範囲・向き・訂正を優先し、下書きのないページに指定モデルを使います。OCR は変換結果に使われ、元の PDF に追加されません。
- 変換と `inspect` だけでは検索結果や保存候補は増えません。同じモデル・角度で自動OCRを実行すると、認識結果を再利用して検索と保存に使えます。GUI の自動OCRは変換・印刷プレビューを離れると再開します。手動で一時停止した場合は再開操作が必要です。

## 4. 33 ツールの一覧

入力の必須項目、型、選択肢、上限は `tools/list` の `inputSchema` で確認できます。「共有」は許可した GUI タブでの利用可否です。

| ツール | 主な入力と用途 | 共有 |
| --- | --- | --- |
| `pdf_capabilities` | 起動権限とセッション数を確認 | 共通 |
| `pdf_open` | `path` で PDF を開く | 単体 |
| `pdf_attach_gui` | `code` で許可済みタブに接続 | GUI |
| `pdf_info` | 現在の版、ページ数、寸法、権限、保存・履歴の状態を確認 | 可 |
| `pdf_close` | 閉じる、または共有タブから切断 | 可 |
| `pdf_render` | `page` の PNG を取得。`edge` は長辺のピクセル数 | 可 |
| `pdf_text` | `page` の本文を取得。`coordinates: true` で座標付き | 可 |
| `pdf_search` | `term` で検索。`pages`、`include_ocr`、`limit` で絞り込む | 可 |
| `pdf_objects` | `page` と `kind` に `text`、`images`、`figures`、`all` のいずれかを指定 | 可 |
| `pdf_area_image` | `page` と `bbox` または `object_id` で範囲・画像を PNG 取得 | 可 |
| `pdf_text_edit` | `page` と `action` で文字を追加・置換・移動・削除 | 可 |
| `pdf_text_replace_all` | `from` と `to` で一致件数を確認。`preview: false` で一括反映 | 可 |
| `pdf_image_edit` | PNG・JPEG の追加・置換、配置の移動・サイズ変更・削除 | 移動・削除 |
| `pdf_page_edit` | 移動、削除、回転、切り抜き、分割、白紙追加、PDF・画像挿入、ページ番号追加 | 外部挿入以外 |
| `pdf_ocr` | 全体、`pages`、`region` の認識、信頼度と行番号の取得 | 手動・確認 |
| `pdf_ocr_angle` | `page` の向きを推定 | 可 |
| `pdf_ocr_list` | 認識下書き、訂正・除外、自動候補を確認。`page` で絞り込む | 可 |
| `pdf_ocr_correct` | `page`、`index`、`text` で行を訂正。空文字は追加しない。`visible` で可視指定 | 可 |
| `pdf_ocr_clear` | 指定ページ、または全手動下書きをクリア | 可 |
| `pdf_ocr_exclude` | `page` と `excluded` で自動保存の除外・解除 | 可 |
| `pdf_ocr_plan` | 保存対象・保留・処理済みになる件数を確認 | 単体 |
| `pdf_ocr_apply` | 手動下書きの追加可能な文字を反映 | 可 |
| `pdf_extract` | `pages` を新しい PDF に抽出。未反映の OCR は含めない | 単体 |
| `pdf_export` | `path`、`format`、`pages`、`dpi`、`ocr`、`images`、`layout` で変換 | 単体 |
| `pdf_compress` | 容量が減る場合に限り圧縮。保持するには別途保存 | 単体 |
| `pdf_history` | 直近 128 件までの操作、対象ページ、版、前後のサイズを確認 | 可 |
| `pdf_undo` | PDF の変更を 1 回戻す | 可 |
| `pdf_redo` | 変更を 1 回やり直す | 可 |
| `pdf_save_as` | `path` を指定して新規の PDF を作成 | 単体 |
| `pdf_overwrite` | 現在の保存元を利用者の確認後に置換 | 単体 |
| `pdf_print_preview` | `options` で面付けし、`face` の PNG、用紙とページの配置を取得 | 単体 |
| `pdf_printers` | 許可された実機プリンターを列挙 | 単体 |
| `pdf_print` | `printer` と `options` を指定し、利用者が承認後に送信 | 単体 |

文字・画像の `action` は `add`、`replace`、`move`、`delete` です。編集対象の `object_id` は同じ版の `pdf_objects` で取得します。文字の組み直しでフォントや配置が変わることがあります。図や全オブジェクトの枠は範囲指定と切り出しに使えます。個々のベクターパスの書き換えや機密情報の完全な墨消しには対応していません。

ページ編集の `action` は `move`、`delete`、`rotate`、`crop`、`split`、`blank`、`insert`、`append_image`、`number` です。`at` は操作後の 1 始まりの位置です。分割時の `vertical: true` は左右、`false` は上下です。一括置換は文字オブジェクト内の完全一致で、大文字と小文字を区別します。通常の検索は空白を除いて正規化し、本文の位置を UTF-16 単位で返します。

切り抜きや分割の境界をまたぐ文字も、`pdf_text_edit` で `object_id` を指定して削除できます。元の位置で置換するには `action: "replace"` で `bbox` を省略します。一括置換も元の枠を維持します。分割の両側に同じ文字が残る場合は、対象ページごとに 1 件と数えます。新規追加・移動・枠を指定した置換では、ページ内の座標を使ってください。

変換は `txt`、`md`、`html`、`docx`、`xlsx`、`pptx`、`png`、`jpg` に対応します。複数ページの PNG・JPG と画像を添付した TXT・MD は拡張子を `.zip` にします。図のみは `images: "figures"`、ページ全体は `images: "pages"`、図の除外は `omit_figures: [{"page":1,"indices":[0]}]` です。位置保持の HTML・PPTX は `layout: "preserve"`、原稿忠実の PPTX は `layout: "faithful"` を使います。

印刷の既定は A4、片面、白黒、余白 5 mm、1 部です。`options` の例は `{"mode":"booklet","range":"1-4","right":true,"color":true,"copies":1,"margin":5}` です。`mode` は `single`、`long`、`short`、`booklet` から選びます。プレビューと印刷には同じ `options` を渡してください。

## 5. 制限と失敗時の確認

- 単体と GUI 接続を合わせて 1 プロセスにつき 8 文書までです。PDF は 512 MiB、挿入画像は 64 MiB、ページ数は 10,000 までです。実行環境と PDF によってはさらに小さい範囲に分ける必要があります。
- 受信は 1 行 2 MiB までです。`pdf_ocr` の明細は合計 8 MiB を目安に省略し、対象番号を `details_omitted` に返します。`details: false` で件数だけを取得できます。一覧が大きすぎる場合は `pdf_ocr_list` に `page` を指定してください。GUI のパイプにも応答上限があります。大きな画像は `edge` や範囲を小さくしてください。
- 認識や変換などの長い処理には `params._meta.progressToken` を指定できます。キャンセルは `notifications/cancelled` に `requestId` を指定します。処理を区切れる時点で停止し、キャンセルした要求には通常応答を返しません。1 ページの処理、変換の生成、印刷ドライバーの処理、表示中の確認画面がすぐには止まらないことがあります。
- 複数ページ処理では完了済みのページが残ることがあります。書き込み開始後の保存や送信済みの印刷は取り消せません。中断や通信断の後は `pdf_info`、`pdf_history`、保存先を確認し、同じ操作の重複実行を避けてください。
- `isError: true` のときは `code` と `message` を確認します。`permission_denied` は起動設定・タブ権限、`protected_pdf` は文書保護、`invalid_path` は許可範囲と拡張子、`already_exists` は保存先の重複、`unsaved_changes` は未保存の編集・OCR、`standalone_only` は共有タブでの非対応を示します。
- クライアントとの通信は [MCP の stdio 仕様](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) に沿った UTF-8 の改行区切り JSON-RPC です。対応版は `2025-11-25`、`2025-06-18`、`2025-03-26`、`2024-11-05` です。接続と呼び出しの詳細は [初期化](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)・[ツール](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)・[進捗](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/progress)・[キャンセル](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/cancellation) を参照してください。

## 開発者向けの確認手順

ビルド済み EXE に対して、作業用の新しいディレクトリに入力コピーと検査結果を作成します。実機印刷は行いません。Python 3.10 以降の標準ライブラリだけで実行できます。`--protected` はテスト用の保護 PDF があるときに指定してください。別途 `--decline-overwrite` を付けると、試験用の架空 PDF で確認ダイアログを表示して「いいえ」を選択し、原本の保持と他プロセスによる変更の検出を調べます。

```powershell
python .\tests\mcp-smoke.py .\out-maimai\maimai-PDF-Editer.exe
```

公式 TypeScript SDK との接続検査は開発時のみ Node.js と `@modelcontextprotocol/sdk` の v1 を使います。テスト用依存関係を別フォルダーへ置く例です。

```powershell
npm.cmd install --prefix .\test-work\sdk --ignore-scripts --no-fund --no-audit @modelcontextprotocol/sdk@1
$env:NODE_PATH = (Resolve-Path .\test-work\sdk\node_modules).Path
node .\tests\mcp-sdk.cjs .\out-maimai\maimai-PDF-Editer.exe
```
