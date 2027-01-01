//! Local MCP adapter. Each document has its own worker, monotonic client
//! revision, and bounded, content-free action history. No raw op passthrough.
#[path = "mcp_actions.rs"]
mod actions;
#[path = "mcp_output.rs"]
mod output;
#[path = "mcp_schema.rs"]
mod schema;
#[path = "mcp_scope.rs"]
mod scope;
#[path = "mcp_transport.rs"]
mod transport;

use crate::{
    gui_bridge::Client,
    output::{FileStamp, Output},
    service::{Request, Session},
};
use anyhow::{Context, Result, ensure};
use scope::Policy;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    ffi::OsString,
    path::PathBuf,
};
use transport::Progress;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

const MAX_DOCUMENTS: usize = 8;
const MAX_HISTORY: usize = 128;
const MAX_TEXT: usize = 8 * 1024 * 1024;

#[derive(Debug)]
struct Fault {
    code: &'static str,
    message: String,
}
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Fault {}
fn problem(code: &'static str, text: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Fault {
        code,
        message: text.into(),
    })
}
fn require(allowed: bool, reason: &str) -> Result<()> {
    if !allowed {
        return Err(problem("permission_denied", reason));
    }
    Ok(())
}

struct ToolResult {
    data: Value,
    image: Option<String>,
}
impl ToolResult {
    fn data(data: Value) -> Self {
        Self { data, image: None }
    }
    fn png(data: Value, image: Value) -> Result<Self> {
        let Value::String(mut png) = image else {
            return Err(problem("invalid_image", "画像を取得できません。"));
        };
        let prefix = "data:image/png;base64,";
        ensure!(
            png.starts_with(prefix) && png.len() > prefix.len(),
            "PNGの画像を取得できません。"
        );
        png.drain(..prefix.len());
        Ok(Self {
            data,
            image: Some(png),
        })
    }
    fn document(mut self, id: &str, revision: u64) -> Self {
        self.data["document_id"] = json!(id);
        self.data["revision"] = json!(revision);
        self
    }
}

pub(crate) fn serve(args: impl Iterator<Item = OsString>) -> Result<()> {
    transport::run(App {
        policy: Policy::parse(args)?,
        tools: schema::tools(),
        documents: HashMap::new(),
    })
}
struct App {
    policy: Policy,
    tools: Vec<Value>,
    documents: HashMap<String, Document>,
}
fn document_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    // SAFETY: random bytes are written only into the supplied, live array.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    ensure!(status == 0, "文書IDを作成できません。");
    Ok(format!("pdf-{:032x}", u128::from_le_bytes(bytes)))
}
enum Backend {
    Local {
        session: Box<Session>,
        source: String,
        stamp: Option<FileStamp>,
    },
    Gui {
        client: Client,
        meta: Value,
    },
}

struct Document {
    backend: Backend,
    revision: u64,
    next_ticket: u64,
    // Accepting a no-op save (e.g. an all-empty reviewed region) can leave
    // the worker revision unchanged. Do not prompt again until OCR changes.
    reviewed_save: bool,
    history: VecDeque<Value>,
}
/// Stable codes for everything that prevents closing without `discard=true`.
fn close_blocker_codes(
    dirty: bool,
    reviewed_save: bool,
    pending: bool,
    modified: bool,
    automatic: bool,
) -> Vec<&'static str> {
    [
        (dirty, "document_modified"),
        (!reviewed_save && pending, "ocr_pending"),
        (!reviewed_save && modified, "ocr_modified"),
        (!reviewed_save && automatic, "automatic_ocr_unsaved"),
    ]
    .into_iter()
    .filter_map(|(blocked, code)| blocked.then_some(code))
    .collect()
}

#[test]
fn close_blockers_explain_unsaved_automatic_ocr() {
    // An uncertain automatic draft blocks closing even when nothing is dirty,
    // pending or modified.
    assert_eq!(
        close_blocker_codes(false, false, false, false, true),
        ["automatic_ocr_unsaved"]
    );
    // A fully reviewed save clears OCR blockers, but never document edits.
    assert!(close_blocker_codes(false, true, true, true, true).is_empty());
    assert_eq!(
        close_blocker_codes(true, true, true, true, true),
        ["document_modified"]
    );
    assert_eq!(
        close_blocker_codes(true, false, true, true, true),
        [
            "document_modified",
            "ocr_pending",
            "ocr_modified",
            "automatic_ocr_unsaved"
        ]
    );
    assert!(close_blocker_codes(false, false, false, false, false).is_empty());
}

impl Document {
    fn meta(&self) -> &Value {
        match &self.backend {
            Backend::Local { session, .. } => &session.meta,
            Backend::Gui { meta, .. } => meta,
        }
    }
    fn gui(&self) -> bool {
        matches!(self.backend, Backend::Gui { .. })
    }
    fn standalone(&self) -> Result<&Session> {
        match &self.backend {
            Backend::Local { session, .. } => Ok(session),
            _ => Err(problem(
                "standalone_only",
                "この処理は単体セッション専用です。共有タブの保存と印刷は画面から行ってください。",
            )),
        }
    }
    fn protected(&self) -> bool {
        self.meta()["protected"] != false || self.meta()["extract"] != true
    }
    fn count(&self) -> usize {
        self.meta()["sizes"].as_array().map_or(0, Vec::len)
    }
    fn snapshot(&self) -> Value {
        let meta = self.meta();
        json!({"page_count":self.count(),"bytes":meta["bytes"],"dirty":meta["dirty"]})
    }
    fn permissions(&self, p: &Policy) -> Value {
        let grant = &self.meta()["guiPermissions"];
        let enabled = !self.protected();
        json!({
            "text":enabled&&p.text&&(!self.gui()||grant["text"]==true),
            "images":enabled&&p.images&&(!self.gui()||grant["images"]==true),
            "edit":enabled&&(!self.gui()||grant["edit"]==true),
            "write":enabled&&!self.gui()&&p.write,
            "overwrite":enabled&&!self.gui()&&p.write&&p.overwrite,
            "print":enabled&&!self.gui()&&p.print&&!self.meta()["printDpi"].is_null()
        })
    }
    fn info(&self, p: &Policy) -> Value {
        let m = self.meta();
        let mut data = json!({"gui":self.gui(),"protected":self.protected(),"page_count":self.count(),"permissions":self.permissions(p)});
        if !self.protected() {
            // A shared tab grants its display name, never a directory path.
            data["file_name"] = m["file"].clone();
            data["sizes_mm"] = m["sizes"].clone();
            data["bytes"] = m["bytes"].clone();
            data["dirty"] = m["dirty"].clone();
            data["can_undo"] = m["undo"].clone();
            data["can_redo"] = m["redo"].clone();
            data["close_blockers"] = json!(self.close_blockers());
            if !self.gui() {
                data["input_check"] = json!("basic_passed");
            }
            if data["permissions"]["text"] == true {
                data["needs_review"] = json!(self.needs_review());
                data["ocr_saved"] = m["ocrSaved"].clone();
                if let Ok(s) = self.standalone() {
                    data["ocr_pending"] = json!(s.ocr.pending());
                    data["ocr_modified"] = json!(s.ocr.modified());
                }
            }
        }
        data
    }
    fn refresh(&mut self) -> Result<()> {
        let before = self.snapshot();
        if let Backend::Gui { client, meta } = &mut self.backend {
            let latest = client.request("info", json!({}))?;
            let changed =
                latest["guiVersion"] != meta["guiVersion"] || latest["rev"] != meta["rev"];
            *meta = latest;
            if changed {
                self.record(
                    "gui_change",
                    &Value::Null,
                    before,
                    true,
                    &BTreeSet::new(),
                    true,
                );
            }
        }
        Ok(())
    }
    fn record(
        &mut self,
        op: &str,
        args: &Value,
        prior: Value,
        changed: bool,
        pages: &BTreeSet<usize>,
        complete: bool,
    ) -> Value {
        let previous = self.revision;
        if changed {
            self.revision += 1;
        }
        let mut entry = json!({"action":op,"from_revision":previous,"revision":self.revision,
            "before":prior,"after":self.snapshot(),"pages":pages.iter().take(200).collect::<Vec<_>>(),
            "target_page_count":pages.len(),"complete":complete});
        // Log only validated enums and numeric identifiers. No source strings,
        // output paths, OCR text, connection codes, or printer names.
        for key in [
            "action",
            "object_id",
            "mode",
            "index",
            "angle",
            "format",
            "at",
        ] {
            if let Some(value) = args.get(key) {
                entry["parameters"][key] = value.clone();
            }
        }
        if self.history.len() >= MAX_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(entry.clone());
        entry
    }
    fn close_blockers(&self) -> Vec<&'static str> {
        if let Backend::Local { session, .. } = &self.backend {
            close_blocker_codes(
                session.meta["dirty"] == true,
                self.reviewed_save,
                session.ocr.pending(),
                session.ocr.modified(),
                session.ocr.has_automatic_draft(&session.meta),
            )
        } else {
            Vec::new()
        }
    }
    /// Pages with unsaved automatic OCR, numbered like `ocr_saved`.
    fn needs_review(&self) -> BTreeSet<usize> {
        match &self.backend {
            Backend::Local { session, .. } if !self.reviewed_save => {
                session.ocr.automatic_draft_pages(&session.meta)
            }
            _ => BTreeSet::new(),
        }
    }
    fn unsaved(&self) -> bool {
        !self.close_blockers().is_empty()
    }
    fn check_revision(&self, args: &Value) -> Result<()> {
        if args["revision"] != self.revision {
            return Err(problem(
                "conflict",
                "文書が変更されました。pdf_info で最新の版を確認し、対象を取得し直してください。",
            ));
        }
        Ok(())
    }
}

impl App {
    fn open(&mut self, tool: &str, args: &Value, p: &Progress) -> Result<ToolResult> {
        if self.documents.len() >= MAX_DOCUMENTS {
            return Err(problem(
                "limit",
                "不要なセッションを pdf_close で閉じてください。",
            ));
        }
        let id = document_id()?;
        p.tick(0, 1);
        let backend = if tool == "pdf_open" {
            let source = args["path"].as_str().unwrap();
            let scoped = self.policy.input(source, &["pdf"])?;
            let stamp = Some(scoped.stamp()?);
            let mut session = Box::<Session>::default();
            session.open_document(&scoped.path)?;
            Backend::Local {
                session,
                source: source.to_owned(),
                stamp,
            }
        } else {
            require(
                self.policy.gui,
                "GUI連携には --allow-gui と対象タブの許可が必要です。",
            )?;
            let (client, meta) = Client::attach(args["code"].as_str().unwrap())?;
            Backend::Gui { client, meta }
        };
        p.check()?;
        let doc = Document {
            backend,
            revision: 1,
            next_ticket: 0,
            reviewed_save: false,
            history: VecDeque::new(),
        };
        let result = ToolResult::data(doc.info(&self.policy)).document(&id, doc.revision);
        self.documents.insert(id, doc);
        p.tick(1, 1);
        Ok(result)
    }
    fn call(&mut self, name: &str, mut args: Value, progress: &Progress) -> Result<ToolResult> {
        if name == "pdf_capabilities" {
            let p = &self.policy;
            return Ok(ToolResult::data(
                json!({"local_files":p.has_root(),"text":p.text,"images":p.images,
                "write":p.write,"gui":p.gui,"print_requires_confirmation":p.print,
                "overwrite_requires_confirmation":p.overwrite,"open_documents":self.documents.len(),
                "max_documents":MAX_DOCUMENTS,"coordinates":"PDF points from displayed top-left; pages start at 1",
                "version":env!("CARGO_PKG_VERSION")}),
            ));
        }
        if matches!(name, "pdf_open" | "pdf_attach_gui") {
            return self.open(name, &args, progress);
        }
        let id = args["document_id"]
            .as_str()
            .context("文書IDがありません。")?
            .to_owned();
        let doc = self.documents.get_mut(&id).ok_or_else(|| {
            problem(
                "unknown_document",
                "セッションがありません。PDFを開き直してください。",
            )
        })?;
        if name == "pdf_info" {
            doc.refresh()?;
            return Ok(ToolResult::data(doc.info(&self.policy)).document(&id, doc.revision));
        }
        if name == "pdf_history" && doc.gui() {
            doc.refresh()?;
        }
        doc.check_revision(&args)?;
        if name == "pdf_close" {
            if doc.unsaved() && args["discard"] != true {
                let info = doc.info(&self.policy);
                let message = format!(
                    "未保存の編集または認識結果があります。close_blockers={}、needs_review={}。該当する内容を確認して保存するか discard=true を明示してください。",
                    json!(doc.close_blockers()),
                    info["needs_review"]
                );
                return Err(problem("unsaved_changes", message));
            }
            let result = ToolResult::data(json!({"closed":true,"detached":doc.gui()}))
                .document(&id, doc.revision);
            self.documents.remove(&id);
            return Ok(result);
        }
        if doc.protected() {
            return Err(problem(
                "protected_pdf",
                "保護PDFの内容や画面確認用データはAIに渡せません。",
            ));
        }
        let params = args.as_object_mut().unwrap();
        params.remove("document_id");
        params.remove("revision");
        let before = doc.snapshot();
        let mut context = Action {
            doc,
            policy: &self.policy,
            progress,
            changed: false,
            pages: BTreeSet::new(),
        };
        let mut result = context.run(name, &args);
        if result.is_err()
            && let Err(cancelled) = progress.check()
        {
            result = Err(cancelled);
        }
        if context.changed
            || result.is_ok() && matches!(name, "pdf_extract" | "pdf_export" | "pdf_print")
        {
            let diff = context.doc.record(
                name,
                &args,
                before,
                context.changed,
                &context.pages,
                result.is_ok(),
            );
            match &mut result {
                Ok(output) => output.data["change"] = diff,
                Err(e) => {
                    let code = e.downcast_ref::<Fault>().map_or("partial", |err| err.code);
                    return Err(problem(
                        code,
                        format!(
                            "{e} 一部の処理は完了しています。pdf_info と pdf_history で確認してください。"
                        ),
                    ));
                }
            }
        }
        let mut response = result?;
        ensure!(
            response.data.is_object(),
            "コマンドの結果形式を確認できません。"
        );
        response.data["dirty"] = doc.meta()["dirty"].clone();
        Ok(response.document(&id, doc.revision))
    }
}

struct Action<'a> {
    doc: &'a mut Document,
    policy: &'a Policy,
    progress: &'a Progress,
    changed: bool,
    pages: BTreeSet<usize>,
}
fn is_gui_conflict(message: &str) -> bool {
    matches!(
        message,
        "画面で文書または OCR 下書きが変更されました。文書情報を再取得してください。"
            | "対象の文書が変更されました。"
            | "文書が変更されています。"
            | "競合"
    )
}

#[test]
fn gui_conflict_matches_revision_errors() {
    for message in [
        "画面で文書または OCR 下書きが変更されました。文書情報を再取得してください。",
        "対象の文書が変更されました。",
        "文書が変更されています。",
        "競合",
    ] {
        assert!(is_gui_conflict(message), "{message}");
    }
}

#[test]
fn gui_conflict_ignores_validation_errors() {
    for message in [
        "文字を選択して変更してください",
        "文字を選択して変更してください。",
        "画面で編集中です。先に変更を反映またはキャンセルしてください。",
        "競合する設定を確認してください。",
    ] {
        assert!(!is_gui_conflict(message), "{message}");
    }
}

impl Action<'_> {
    fn pages(&self, args: &Value) -> Result<Vec<usize>> {
        let count = self.doc.count();
        let pages = if let Some(numbers) = args["pages"].as_array() {
            numbers
                .iter()
                .map(|p| p.as_u64().unwrap() as usize)
                .collect::<Vec<_>>()
        } else {
            (1..=count).collect()
        };
        if !pages.iter().all(|n| (1..=count).contains(n)) {
            return Err(problem("invalid_page", "対象ページが文書の範囲外です。"));
        }
        Ok(pages)
    }
    fn send(&mut self, op: &str, body: Value) -> Result<Value> {
        self.request(op, body, None, None)
    }
    fn request(
        &mut self,
        op: &str,
        mut body: Value,
        input: Option<PathBuf>,
        output: Option<Output>,
    ) -> Result<Value> {
        if !matches!(op, "cancelOcrSave" | "cancelExport") {
            self.progress.check()?;
        }
        body["rev"] = self.doc.meta()["rev"].clone();
        let page = body["page"].as_u64().map(|v| v as usize);
        let edit = matches!(
            op,
            "overlay"
                | "pages"
                | "image"
                | "compress"
                | "undo"
                | "redo"
                | "save"
                | "ocrApply"
                | "ocrCorrect"
                | "ocrRecognize"
                | "ocrClear"
                | "ocrExclude"
        ) && body["action"] != "extract";
        let mut targets = if edit || body["action"] == "extract" {
            body["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_u64().map(|n| n as usize))
                .chain(
                    body["lines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l["page"].as_u64().map(|n| n as usize)),
                )
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        targets.extend(page);
        targets.extend(body["textEdit"]["page"].as_u64().map(|n| n as usize));
        let replaces_page = matches!(op, "overlay" | "image")
            || (op == "pages"
                && matches!(
                    body["action"].as_str(),
                    Some("delete" | "split" | "rotate" | "crop")
                ));
        if replaces_page
            && let Backend::Local { session, .. } = &self.doc.backend
            && !session.ocr.modified_pages().is_disjoint(&targets)
        {
            return Err(problem(
                "conflict",
                "変更するページに未反映のOCR訂正があります。先に pdf_ocr_apply で反映するか、pdf_ocr_clear で破棄してください。",
            ));
        }
        self.doc.next_ticket += 1;
        let value = match &mut self.doc.backend {
            Backend::Local { session, .. } => {
                let request = Request {
                    id: self.doc.next_ticket,
                    tab: 1,
                    op: op.into(),
                    files: input.into_iter().collect(),
                    output,
                    body,
                };
                session.command(request, &self.progress.cancel, &|n, total| {
                    self.progress.tick(n, total)
                })?
            }
            Backend::Gui { client, meta } => {
                if input.is_some() || output.is_some() {
                    return Err(problem(
                        "standalone_only",
                        "GUI連携ではファイルを指定できません。",
                    ));
                }
                let mut reply = client.request(op, body).map_err(|e| {
                    let message = e.to_string();
                    if is_gui_conflict(&message) {
                        problem("conflict", message)
                    } else {
                        e
                    }
                })?;
                ensure!(
                    !edit || reply.is_object(),
                    "共有タブで処理の結果を確認できません。文書を再確認してください。"
                );
                if reply["guiVersion"].is_u64() {
                    if reply["rev"].is_u64() && reply["sizes"].is_array() {
                        *meta = reply.clone();
                        if let Some(fields) = meta.as_object_mut() {
                            fields.remove("ocrPages");
                        }
                    } else {
                        meta["guiVersion"] = reply["guiVersion"].clone();
                    }
                    reply.as_object_mut().unwrap().remove("guiVersion");
                }
                reply
            }
        };
        if edit || op == "ocrPrime" && value["status"] == "ready" {
            self.changed = true;
            if op != "save" {
                self.doc.reviewed_save = false;
            }
            self.pages.extend(targets);
        }
        Ok(value)
    }
}
