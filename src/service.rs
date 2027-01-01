//! A serialized session shared by the GUI and local clients. Native dialogs
//! and the scoped file broker supply paths separately from command data.
//! PDFium, OCR, and image decoding all run in AppContainer.
#[path = "print_preview.rs"]
mod print_preview;
#[path = "readers.rs"]
mod readers;
#[path = "service_safety.rs"]
mod service_safety;
#[path = "text_scan.rs"]
mod text_scan;
#[path = "thumbnails.rs"]
mod thumbnails;
use crate::{
    layout::{Plan, Size},
    output::Output,
    printer,
    sandbox::Worker,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(Deserialize)]
pub struct Request {
    pub id: u64,
    pub tab: u64,
    pub op: String,
    #[serde(skip)]
    pub files: Vec<PathBuf>,
    #[serde(skip)]
    pub output: Option<Output>,
    #[serde(flatten)]
    pub body: Value,
}
impl Request {
    fn output(&self) -> Result<&Output> {
        self.output.as_ref().context("保存先を選択してください。")
    }
    fn path(&self) -> Result<&Path> {
        ensure!(
            self.files.len() == 1 && self.files[0].is_absolute(),
            "ファイルを1つ指定してください。"
        );
        Ok(&self.files[0])
    }
}

pub enum Event {
    Call(Request),
    Reply(u64, Result<Value>),
    Preview(u64, Vec<u8>),
    Close,
    Visibility(bool),
    Progress(u64, usize, usize),
}

// Small thumbnails are cheaper to post inline than to map into WebView2.
// 52 MiB also covers an incompressible 3600 × 3600 RGBA frame plus PNG framing.
const SHARED_MIN: usize = 32 * 1024;
const PREVIEW_MAX: usize = 52 * 1024 * 1024;
pub fn preview_url(png: &[u8]) -> Value {
    const PREFIX: &str = "data:image/png;base64,";
    let mut url = String::with_capacity(PREFIX.len() + png.len().div_ceil(3) * 4);
    url.push_str(PREFIX);
    STANDARD.encode_string(png, &mut url);
    Value::String(url)
}
fn preview_event(id: u64, shared: bool, png: Vec<u8>) -> Result<Event> {
    ensure!(
        png.len() <= PREVIEW_MAX && png.starts_with(b"\x89PNG\r\n\x1a\n"),
        "画像を読み込めません。"
    );
    if shared && png.len() >= SHARED_MIN {
        Ok(Event::Preview(id, png))
    } else {
        Ok(Event::Reply(id, Ok(preview_url(&png))))
    }
}
#[derive(Clone)]
pub struct Sender {
    pub tx: mpsc::Sender<Event>,
    pub target: usize,
}
pub const WAKE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 51;
impl Sender {
    pub fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            // No pointers or application data are placed in the system message.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    self.target as _,
                    WAKE,
                    0,
                    0,
                );
            }
        }
    }
}

pub struct Service {
    tx: mpsc::SyncSender<Request>,
    cancel: Arc<AtomicBool>,
    protected: Arc<AtomicBool>,
}
impl Service {
    pub fn start(ui: Sender, startup: Option<PathBuf>) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Request>(48);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let protected = Arc::new(AtomicBool::new(false));
        let lock = protected.clone();
        std::thread::Builder::new()
            .name("pdf-bridge".into())
            .spawn(move || {
                let mut state = Session::default();
                // The UI claims this result once it is ready. Keep failures
                // on the normal document-open error path, even for slow drives.
                let mut prepared = startup.map(|file| {
                    let path = std::path::absolute(file)?;
                    let mut info = state.gui_input(path, 0, None)?;
                    // Only a hint for the first view. A failed render must
                    // not prevent a valid document from opening.
                    if let Some(worker) = state.worker.as_mut()
                        && let Ok((_, png)) = worker.request(
                            json!({"op":"render","page":1,"edge":1200,"color":true}),
                            &[],
                        )
                    {
                        state.cover = Some(png);
                        info["startupEdge"] = json!(1200);
                    }
                    Ok(info)
                });
                lock.store(state.meta["protected"] == true, Ordering::Release);
                loop {
                    // End abandoned readers even if the UI's final message
                    // was lost. An idle editor normally blocks without a timer.
                    let request = if state.scan.is_some() || state.thumbnails.is_some() {
                        match rx.recv_timeout(std::time::Duration::from_secs(10)) {
                            Ok(request) => request,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                state.scan = None;
                                state.thumbnails = None;
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else if let Ok(request) = rx.recv() {
                        request
                    } else {
                        break;
                    };
                    let id = request.id;
                    if request.op == "render" && !request.body["thumbReader"].is_null() {
                        if state.submit_thumbnail(&request).is_none() {
                            ui.send(Event::Reply(id, Ok(Value::Null)));
                        }
                        continue;
                    }
                    let reply = if request.op == "startup" {
                        Event::Reply(id, prepared.take().unwrap_or_else(|| Ok(Value::Null)))
                    } else if request.op == "render" {
                        state
                            .preview(request)
                            .unwrap_or_else(|e| Event::Reply(id, Err(e)))
                    } else {
                        Event::Reply(id, state.run(request, &ui, &stop))
                    };
                    lock.store(state.meta["protected"] == true, Ordering::Release);
                    ui.send(reply);
                }
            })?;
        Ok(Self {
            tx,
            cancel,
            protected,
        })
    }
    pub fn protected(&self) -> bool {
        self.protected.load(Ordering::Acquire)
    }
    pub fn submit(&self, r: Request) -> Result<()> {
        if matches!(r.op.as_str(), "print" | "safetyDetail") {
            self.cancel.store(false, Ordering::Release);
        }
        self.tx
            .try_send(r)
            .map_err(|_| anyhow::anyhow!("処理中です。少し待ってからお試しください。"))
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

pub fn read(path: &Path, pdf: bool) -> Result<Vec<u8>> {
    if pdf {
        ensure!(is_pdf(path), "PDFファイルを指定してください。")
    } else {
        ensure!(
            path.extension().is_some_and(|e| ["jpg", "jpeg", "png"]
                .iter()
                .any(|s| e.eq_ignore_ascii_case(s))),
            "PNG または JPEG 画像を指定してください。"
        )
    }
    let f = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .context("ファイルを開けません。保存先とドライブの接続を確認してください。")?;
    let info = f.metadata()?;
    let len = info.len();
    ensure!(
        info.is_file()
            && len >= 8
            && len
                <= if pdf {
                    512 * 1024 * 1024
                } else {
                    64 * 1024 * 1024
                },
        "ファイルサイズを確認してください。上限はPDF 512 MB、画像 64 MBです。"
    );
    let mut data = Vec::new();
    data.try_reserve_exact(len as usize)?;
    f.take(len).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 == len,
        "ファイルを最後まで読み込めません。"
    );
    Ok(data)
}

fn write(target: &Output, bytes: &[u8]) -> Result<Value> {
    ensure!(!bytes.is_empty(), "保存する内容がありません。");
    let path = target.path();
    if is_pdf(path) {
        ensure!(bytes.starts_with(b"%PDF-"), "PDFの出力を確認できません。");
    }
    target.write(|file| file.write_all(bytes))?;
    Ok(json!({"name":name(path),"bytes":bytes.len()}))
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn checked_raster(info: &Value, pixels: Vec<u8>) -> Result<crate::pdf::Raster> {
    let width: i32 = serde_json::from_value(info["w"].clone())?;
    let height: i32 = serde_json::from_value(info["h"].clone())?;
    ensure!(
        (1..=5200).contains(&width)
            && (1..=5200).contains(&height)
            && pixels.len() == (width * height * 4) as usize,
        "画像サイズが不正です。"
    );
    Ok(crate::pdf::Raster {
        width,
        height,
        pixels,
    })
}

#[derive(Default)]
pub(crate) struct Session {
    review: Option<service_safety::Pending>,
    inserting: Option<Vec<u8>>,
    generation: u64,
    link_ticket: Option<service_safety::LinkTicket>,
    cover: Option<Vec<u8>>,
    worker: Option<Worker>,
    pub(crate) meta: Value,
    pub(crate) ocr: crate::ocr_session::OcrSession,
    file: String,
    pending_export: Option<Request>,
    scan: Option<text_scan::Scan>,
    thumbnails: Option<thumbnails::Pool>,
}
impl Session {
    fn check_revision(&self, r: &Request) -> Result<()> {
        ensure!(self.worker.is_some(), "PDFを開いてください。");
        ensure!(
            r.body["rev"].is_null() || r.body["rev"] == self.meta["rev"],
            "文書が変更されています。"
        );
        Ok(())
    }
    fn preview(&mut self, mut r: Request) -> Result<Event> {
        self.check_revision(&r)?;
        let shared = r.body["sharedPreview"] == true;
        if r.body["page"] == 1
            && r.body["edge"] == 1200
            && r.body["color"] == true
            && let Some(png) = self.cover.take()
        {
            #[cfg(feature = "ui-test")]
            crate::browser::trace("startup cover hit");
            return preview_event(r.id, shared, png);
        }
        r.body["op"] = json!("render");
        let (_, png) = self.worker.as_mut().unwrap().request(r.body, &[])?;
        preview_event(r.id, shared, png)
    }
    fn update(&mut self, mut info: Value) -> Result<Value> {
        if info["rev"] != self.meta["rev"] {
            self.link_ticket = None;
            self.generation += 1;
            self.cover = None;
            self.scan = None;
            self.thumbnails = None;
        }
        let n = info["sizes"]
            .as_array()
            .context("PDFのページが不明です。")?
            .len();
        ensure!((1..=10000).contains(&n), "ページ数が範囲外です。");
        info["file"] = json!(self.file);
        self.meta = info.clone();
        Ok(info)
    }
    pub(crate) fn plan(&self, options: &Value) -> Result<Plan> {
        let sizes: Vec<Size> = self.meta["sizes"]
            .as_array()
            .context("文書を開いてください。")?
            .iter()
            .map(|s| Size {
                w: s["w"].as_f64().unwrap_or_default(),
                h: s["h"].as_f64().unwrap_or_default(),
            })
            .collect();
        ensure!(
            sizes.iter().all(|s| s.w > 0. && s.h > 0.),
            "ページ寸法が不正です。"
        );
        Plan::new(&sizes, serde_json::from_value(options.clone())?)
    }
    // WebView-specific adapters stay out of the headless command interface.
    fn run(&mut self, r: Request, ui: &Sender, cancel: &AtomicBool) -> Result<Value> {
        match r.op.as_str() {
            "open" | "drop" => self.gui_input(r.path()?.to_owned(), r.id, None),
            "pages" if r.body["action"] == "insert" && is_pdf(r.path()?) => {
                self.check_revision(&r)?;
                self.gui_input(r.path()?.to_owned(), r.id, Some(r))
            }
            "reviewCancel" | "reviewProceed" => self.decide_input(&r),
            "linkCancel" => {
                self.link_ticket = None;
                Ok(Value::Null)
            }
            "safetyPage" | "openLink" | "linkAddress" => self.gui_links(&r, ui),
            "safetyDetail" => self.detailed(&r, ui, cancel),
            "thumbnailReaders" => {
                self.check_revision(&r)?;
                self.thumbnail_readers(&r, ui)
            }
            "copy" => {
                self.check_revision(&r)?;
                ensure!(
                    self.meta["extract"] == true,
                    "この文書では文字をコピーできません。"
                );
                let text = r.body["text"]
                    .as_str()
                    .context("文字を選択してください。")?;
                crate::dialogs::copy_text(ui.target as _, text)?;
                Ok(json!(true))
            }
            "imageCopy" | "areaCopy" => {
                let bmp = self.bitmap(r)?;
                #[cfg(feature = "ui-test")]
                if std::env::var("PDF_EDITOR_TEST_CASE").as_deref() == Ok("artwork-catalog") {
                    return Ok(json!({"w":bmp.width,"h":bmp.height}));
                }
                crate::dialogs::copy_image(
                    ui.target as _,
                    bmp.width as u32,
                    bmp.height as u32,
                    &bmp.pixels,
                )?;
                Ok(json!(true))
            }
            _ => {
                let tab = r.tab;
                // The GUI flag belongs to the last print job until the next
                // print starts. It must never cancel a later GUI save.
                let active = AtomicBool::new(false);
                let cancel = if r.op == "print" { cancel } else { &active };
                self.command(r, cancel, &|done, total| {
                    ui.send(Event::Progress(tab, done, total))
                })
            }
        }
    }
    fn bitmap(&mut self, mut r: Request) -> Result<crate::pdf::Raster> {
        self.check_revision(&r)?;
        ensure!(
            self.meta["protected"] == false && self.meta["extract"] == true,
            "この文書では画像を取得できません。"
        );
        r.body["op"] = match r.op.as_str() {
            "imageCopy" | "imagePng" => json!("imageCopy"),
            "areaCopy" | "areaPng" => json!("areaCopy"),
            _ => bail!("画像の操作が不正です。"),
        };
        let (info, pixels) = self.worker.as_mut().unwrap().request(r.body, &[])?;
        checked_raster(&info, pixels)
    }
    pub(crate) fn command(
        &mut self,
        mut r: Request,
        cancel: &AtomicBool,
        progress: &dyn Fn(usize, usize),
    ) -> Result<Value> {
        // Complete the print transaction here, not in a later browser
        // callback. Losing focus, cancellation and driver errors must never
        // leave an edited document available for a subsequent print.
        if self.meta["printOnly"] == true && matches!(r.op.as_str(), "print" | "discardPrint") {
            let print = r.op == "print";
            let outcome = if print {
                self.execute(r, cancel, progress)
            } else {
                Ok(Value::Null)
            };
            let reset = self
                .worker
                .as_mut()
                .context("文書を開いてください。")
                .and_then(|worker| worker.request(json!({"op":"discardPrint"}), &[]))
                .and_then(|(info, _)| self.update(info));
            let Ok(meta) = reset else {
                *self = Self::default();
                return Ok(
                    json!({"closed":true,"error":"一時変更を破棄するため文書を閉じました。もう一度開いてください。"}),
                );
            };
            let cancelled = !print || (outcome.is_err() && cancel.load(Ordering::Acquire));
            let error = outcome
                .err()
                .filter(|_| !cancelled)
                .map(|e| format!("{e:#}"));
            return Ok(
                json!({"printed":print && !cancelled && error.is_none(), "cancelled":cancelled, "error":error, "meta":meta}),
            );
        }
        let op = r.op.clone();
        if matches!(
            op.as_str(),
            "open" | "drop" | "close" | "printers" | "cancelExport"
        ) {
            return self.execute(r, cancel, progress);
        }
        self.check_revision(&r)?;
        match op.as_str() {
            "render" => {
                r.body["sharedPreview"] = json!(false);
                let Event::Reply(_, reply) = self.preview(r)? else {
                    bail!("画像を取得できません。")
                };
                return reply;
            }
            "imagePng" | "areaPng" => return Ok(preview_url(&self.bitmap(r)?.rgba_png()?)),
            "searchHits" => {
                ensure!(
                    self.meta["protected"] == false && self.meta["extract"] == true,
                    "この文書では検索できません。"
                );
                let page = serde_json::from_value(r.body["page"].clone())?;
                let limit = r.body["limit"].as_u64().unwrap_or(1000).min(10000) as usize;
                let text = r.body["text"].as_str().context("本文がありません。")?;
                let term = r.body["term"].as_str().context("検索語がありません。")?;
                ensure!(!term.is_empty(), "検索語が空です。");
                return Ok(Value::Array(crate::edit_api::search_hits(
                    text, page, term, limit,
                )));
            }
            "ocrRecognize" | "ocrCorrect" | "ocrClear" | "ocrExclude" | "ocrList" | "ocrApply" => {
                ensure!(
                    self.meta["protected"] == false && self.meta["extract"] == true,
                    "この文書ではOCRの下書きを操作できません。"
                );
            }
            _ => {}
        }
        if op == "ocrRecognize" {
            r.body["review"] = json!(true);
        }
        self.ocr.before(&op, &mut r.body, &self.meta)?;
        if op == "ocrFind" && !self.ocr.prepare_find(&mut r.body, &self.meta)? {
            // Null means this page has no eligible index yet. An empty array
            // means it was searched and had no matches. Only a cache miss
            // should be retried by the GUI when recognition completes.
            return Ok(Value::Null);
        }
        match op.as_str() {
            "ocrCorrect" | "ocrClear" | "ocrExclude" | "ocrList" => {
                r.body["op"] = json!(op);
                return self.ocr.review(&r.body, &self.meta);
            }
            "ocrRecognize" => {
                r.op = "ocr".into();
                let opts = r.body.clone();
                let reply = self.execute(r, cancel, progress)?;
                ensure!(!cancel.load(Ordering::Acquire), "認識を中止しました。");
                return self.ocr.register(&opts, &reply);
            }
            "ocrApply" => {
                r.op = "overlay".into();
                r.body["ocrDrafts"] = self.ocr.drafts(false, &self.meta);
            }
            _ => {}
        }
        // No cloning of image data, text, export results or a large page table
        // on the hot read paths. Only commands changing OCR state need a hook.
        if !matches!(
            op.as_str(),
            "pages"
                | "overlay"
                | "image"
                | "ocrApply"
                | "undo"
                | "redo"
                | "compress"
                | "save"
                | "ocrPrime"
                | "ocrStatus"
                | "printNote"
        ) {
            return self.execute(r, cancel, progress);
        }
        let before = self.meta.clone();
        let mut body = r.body.clone();
        if let Some(obj) = body.as_object_mut() {
            obj.remove("lines");
        }
        let mut reply = self.execute(r, cancel, progress)?;
        self.ocr
            .after(&op, &body, &before, &self.meta, &mut reply)?;
        Ok(reply)
    }
    pub(crate) fn open_document(&mut self, path: &Path) -> Result<Value> {
        let data = read(path, true)?;
        if !crate::safety::quick(path, &data)?.is_empty() {
            return Err(crate::safety::InputWarning.into());
        }
        self.open_bytes(path, data)
    }
    fn open_bytes(&mut self, path: &Path, data: Vec<u8>) -> Result<Value> {
        // Failed opens leave the previous document and undo stack intact.
        let mut worker = Worker::new()?;
        let (info, _) = worker.request(json!({"op":"load"}), &data)?;
        self.file = name(path);
        self.generation += 1;
        self.link_ticket = None;
        self.review = None;
        // Opening another document can reuse the same numeric revision.
        self.cover = None;
        self.scan = None;
        self.thumbnails = None;
        self.worker = Some(worker);
        self.ocr = Default::default();
        self.pending_export = None;
        self.update(info)
    }
    fn execute(
        &mut self,
        mut r: Request,
        cancel: &AtomicBool,
        progress: &dyn Fn(usize, usize),
    ) -> Result<Value> {
        match r.op.as_str() {
            "open" | "drop" => return self.open_document(r.path()?),
            "close" => {
                *self = Self::default();
                return Ok(json!(true));
            }
            "printers" => {
                return Ok(serde_json::to_value(printer::printers(
                    self.meta["protected"] == true,
                )?)?);
            }
            "cancelExport" => {
                if self
                    .pending_export
                    .as_ref()
                    .is_some_and(|req| r.body["ticket"] == req.id)
                {
                    self.pending_export = None;
                }
                return Ok(json!(true));
            }
            "export" => {
                // A single-use ticket binds the user's choice to this document,
                // revision and format. Only the OCR result comes back from JS.
                let prepared = self
                    .pending_export
                    .take()
                    .filter(|req| r.body["ticket"] == req.id)
                    .context("保存先をもう一度選んでください。")?;
                let recognized = r.body["recognized"].take();
                r.body = prepared.body;
                r.body["recognized"] = recognized;
                r.output = prepared.output;
            }
            _ => {}
        }
        self.check_revision(&r)?;
        let writable = self.meta["protected"] == false;
        let print_only = self.meta["printOnly"] == true;
        if matches!(r.op.as_str(), "searchText" | "endSearch") {
            self.thumbnails = None;
            ensure!(
                writable && self.meta["extract"] == true && self.meta["rev"] == r.body["rev"],
                "この文書では並列検索を利用できません。"
            );
            return self.search_text(&r);
        }
        if r.op == "prepareExport" {
            ensure!(writable, "保護された文書は書き出せません。");
            r.output()?;
            let ticket = r.id;
            self.pending_export = Some(r);
            return Ok(json!(ticket));
        }
        r.body["op"] = json!(r.op);
        if r.op == "ocrPlan" {
            r.body["ticket"] = json!(r.id);
        }
        match r.op.as_str() {
            "plan" => {
                ensure!(
                    writable || print_only,
                    "このPDFでは印刷が許可されていません。"
                );
                let plan = self.plan(&r.body["options"])?;
                // The print backend uses the complete plan. WebView only needs
                // sheet geometry, not a second copy of the reading spreads.
                return Ok(json!({
                    "plan": {
                        "opts": plan.opts, "paper": plan.paper,
                        "faces": plan.faces, "placements": plan.placements
                    },
                    "summary":plan.summary()
                }));
            }
            "print" => {
                ensure!(
                    writable || print_only,
                    "このPDFでは印刷が許可されていません。"
                );
                let plan = self.plan(&r.body["options"])?;
                let queue = r.body["queue"]
                    .as_str()
                    .context("プリンターを選択してください。")?;
                ensure!(
                    !print_only || (queue != printer::PDF_QUEUE && r.output.is_none()),
                    "印刷専用モードではファイルに出力できません。"
                );
                let output = if queue == printer::PDF_QUEUE {
                    Some(r.output()?)
                } else {
                    None
                };
                let job = printer::Job {
                    name: &self.file,
                    queue,
                    output,
                    plan: &plan,
                    cancel,
                    physical_only: print_only || r.body["physicalOnly"] == true,
                };
                job.send(
                    self.worker.as_mut().unwrap(),
                    self.meta["printDpi"].as_u64().map(|n| n.min(300) as u16),
                    progress,
                )?;
                return Ok(json!(true));
            }
            "textFile" => {
                ensure!(writable, "保護された文書は書き出せません。");
                let text = r.body["text"].as_str().context("文字がありません。")?;
                return write(r.output()?, text.as_bytes());
            }
            "export" | "save" | "compress" => {
                ensure!(writable, "保護された文書は保存できません。")
            }
            "overlay" | "pages" | "image" | "undo" | "redo" | "printNote" | "editBounds" => {
                if !writable {
                    let rights: crate::print_edits::Rights =
                        serde_json::from_value(self.meta["rights"].clone())?;
                    ensure!(
                        print_only && rights.permits(&r.op, &r.body["action"]),
                        "この操作は文書の権限で許可されていません。"
                    );
                }
            }
            "ocrPrime" | "ocrStatus" | "ocrFind" | "ocrPlan" | "cancelOcrSave" => ensure!(
                writable && self.meta["extract"] == true,
                "このPDFでは自動OCRや認識結果の検索はできません。"
            ),
            "content" | "ocr" | "angle" | "imageBoxes" | "figureBoxes" | "objectBoxes" => {}
            _ => bail!("未対応の操作です。"),
        }
        let mut blob = Vec::new();
        if r.op == "pages" && matches!(r.body["action"].as_str(), Some("insert" | "appendImage")) {
            let pdf = is_pdf(r.path()?);
            blob = if pdf && let Some(bytes) = self.inserting.take() {
                bytes
            } else {
                let data = read(r.path()?, pdf)?;
                if pdf && !crate::safety::quick(r.path()?, &data)?.is_empty() {
                    return Err(crate::safety::InputWarning.into());
                }
                data
            };
            if !pdf {
                r.body["action"] = json!("appendImage");
            }
        } else if r.op == "image" && matches!(r.body["action"].as_str(), Some("add" | "replace")) {
            blob = read(r.path()?, false)?;
        }
        let extract = r.op == "pages" && r.body["action"] == "extract";
        let query = std::mem::take(&mut r.body);
        let worker = self.worker.as_mut().unwrap();
        let (info, data) = worker.request(query, &blob)?;
        // Export and OCR save generate the complete result in AppContainer.
        // A cancellation received during generation must leave no output.
        if extract || matches!(r.op.as_str(), "save" | "export") {
            ensure!(!cancel.load(Ordering::Acquire), "保存を中止しました。");
        }
        if extract {
            return write(r.output()?, &data);
        }
        match r.op.as_str() {
            "content" | "editBounds" | "ocr" | "ocrPrime" | "ocrStatus" | "ocrFind" | "ocrPlan"
            | "cancelOcrSave" | "angle" | "imageBoxes" | "figureBoxes" | "objectBoxes" => Ok(info),
            "export" => Ok(json!({"output":write(r.output()?,&data)?,"report":info})),
            "save" => {
                let file = r.output()?;
                let output = write(file, &data)?;
                let (meta, _) =
                    worker.request(json!({"op":"saved","ocrTicket":info["ocrTicket"]}), &[])?;
                self.file = name(file.path());
                Ok(json!({"output":output,"meta":self.update(meta)?}))
            }
            _ => self.update(info),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_transport_keeps_the_original_bytes() -> Result<()> {
        assert!(preview_event(1, true, b"invalid".to_vec()).is_err());
        for size in [8, 9, 10, SHARED_MIN - 1, SHARED_MIN, SHARED_MIN + 1] {
            let mut png = vec![123; size];
            png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
            for shared in [false, true] {
                match preview_event(77, shared, png.clone())? {
                    Event::Preview(77, bytes) => {
                        assert!(shared && size >= SHARED_MIN);
                        assert_eq!(bytes, png);
                    }
                    Event::Reply(77, Ok(url)) => {
                        assert!(!shared || size < SHARED_MIN);
                        assert_eq!(
                            url,
                            format!("data:image/png;base64,{}", STANDARD.encode(&png))
                        );
                    }
                    _ => panic!("unexpected preview response"),
                }
            }
        }
        Ok(())
    }
    #[test]
    fn a_document_request_must_identify_its_tab() {
        let missing = json!({"id": 1, "op": "close"});
        assert!(serde_json::from_value::<Request>(missing).is_err());
        let valid = json!({"id": 2, "tab": 7, "op": "close"});
        let request = serde_json::from_value::<Request>(valid).unwrap();
        assert_eq!((request.id, request.tab), (2, 7));
    }
    #[test]
    fn paths_are_never_taken_from_json() {
        let r: Request = serde_json::from_value(json!({
            "id": 1, "tab": 7, "op": "open",
            "files": ["C:\\not-selected.pdf"], "file": "C:\\not-selected.pdf",
            "output": {"path": "C:\\not-selected.pdf", "overwrite": true}
        }))
        .unwrap();
        assert!(r.path().is_err());
        assert!(r.output().is_err());
    }
    #[test]
    fn existing_files_are_untouched() {
        let file = std::env::temp_dir().join(format!("pdf-write-test-{}.txt", std::process::id()));
        let target = Output::new(file.clone());
        let result = write(&target, b"original").unwrap();
        assert_eq!(result["bytes"], 8);
        assert!(write(&target, b"new").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        std::fs::remove_file(&file).unwrap();
    }
}
