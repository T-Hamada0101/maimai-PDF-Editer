//! A short-lived, revocable grant for exactly one existing editor tab.
//! Only the WebView's existing command handlers may change that document.
//! The pipe worker has no PDF, file, clipboard, printer, or script access.
#[cfg(feature = "ui-test")]
#[path = "gui_bridge_check.rs"]
pub(crate) mod check;
#[path = "gui_bridge_pipe.rs"]
mod pipe;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

const GRANT: Duration = Duration::from_secs(3600);
const EXPIRED: &str = "AI 連携の許可がありません。対象のタブを確認してください。";
const BUSY: &str = "画面が応答しません。文書情報を再確認してください。";
const INVALID: &str = "AI 連携で許可されていない操作または引数です。";

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Permissions {
    text: bool,
    images: bool,
    edit: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Op {
    Info,
    Content,
    Render,
    ImageBoxes,
    FigureBoxes,
    ObjectBoxes,
    ImagePng,
    AreaPng,
    Angle,
    Ocr,
    OcrFind,
    OcrRecognize,
    OcrCorrect,
    OcrClear,
    OcrExclude,
    OcrList,
    OcrApply,
    Overlay,
    Pages,
    Image,
    Undo,
    Redo,
}

impl Op {
    fn changes(self) -> bool {
        use Op::*;
        matches!(
            self,
            Overlay
                | Pages
                | Image
                | Undo
                | Redo
                | OcrRecognize
                | OcrCorrect
                | OcrClear
                | OcrExclude
                | OcrApply
        )
    }

    fn meta(self) -> bool {
        use Op::*;
        matches!(
            self,
            Info | Overlay | Pages | Image | Undo | Redo | OcrApply
        )
    }

    fn validate(self, grant: Permissions, body: &Value) -> Result<()> {
        use Op::*;
        // Never forward arbitrary named commands, dialogs, paths, worker
        // tickets, user-selected files, OCR state, or WebView request IDs.
        if self.changes() {
            ensure!(grant.edit, "このタブの編集は許可されていません。");
        }
        match self {
            Content | Overlay | Angle | Ocr | OcrFind | OcrRecognize | OcrCorrect | OcrClear
            | OcrExclude | OcrList | OcrApply => {
                ensure!(grant.text, "文字の取得は許可されていません。")
            }
            Render | ImageBoxes | FigureBoxes | ObjectBoxes | ImagePng | AreaPng | Image => {
                ensure!(grant.images, "画像の取得は許可されていません。")
            }
            Info | Pages | Undo | Redo => {}
        }
        let fields: &[&str] = match self {
            Info | Undo | Redo | OcrApply => &[],
            Content => &["page", "detail", "replaceFrom", "replaceTo"],
            Render => &["page", "edge", "color"],
            ImageBoxes | FigureBoxes | ObjectBoxes => &["page", "detail"],
            ImagePng => &["page", "objectId"],
            AreaPng => &["page", "bbox"],
            Ocr | OcrRecognize => &["page", "model", "orient", "manual", "region", "review"],
            OcrFind => &["page", "model", "orient", "manual", "term"],
            OcrCorrect => &["page", "index", "text", "visible"],
            OcrList | OcrClear | Angle => &["page"],
            OcrExclude => &["page", "excluded"],
            Overlay => &["textEdit", "lines"],
            Pages => &[
                "action", "pages", "at", "angle", "margins", "vertical", "reverse", "fraction",
            ],
            Image => &["page", "action", "objectId", "bbox", "visibleOnly"],
        };
        let object = body.as_object().context(INVALID)?;
        ensure!(
            object
                .keys()
                .all(|k| k == "rev" || fields.contains(&k.as_str())),
            "{INVALID}"
        );
        ensure!(self == Info || body["rev"].is_u64(), "{INVALID}");
        if fields.contains(&"page")
            && !(matches!(self, OcrClear | OcrList) && body["page"].is_null())
        {
            ensure!(
                body["page"]
                    .as_u64()
                    .is_some_and(|n| (1..=10000).contains(&n)),
                "{INVALID}"
            );
        }
        match self {
            Pages => {
                let cmd: crate::pdf::PageEdit = serde_json::from_value(body.clone())?;
                ensure!(
                    matches!(
                        cmd.action.as_str(),
                        "move" | "delete" | "rotate" | "blank" | "crop" | "split"
                    ) && !cmd.pages.is_empty()
                        && cmd.pages.len() <= 10000
                        && cmd.pages.iter().all(|n| (1..=10000).contains(n))
                        && (!matches!(cmd.action.as_str(), "move" | "blank")
                            || body["at"].is_u64()),
                    "{INVALID}"
                );
            }
            Image => {
                let cmd: crate::pdf::ImageEdit = serde_json::from_value(body.clone())?;
                ensure!(
                    matches!(cmd.action.as_str(), "move" | "delete") && cmd.id.is_some(),
                    "{INVALID}"
                );
            }
            Overlay => {
                if object.contains_key("textEdit") {
                    let text = body["textEdit"].as_object().context(INVALID)?;
                    ensure!(
                        !object.contains_key("lines")
                            && text.keys().all(|k| matches!(
                                k.as_str(),
                                "page"
                                    | "action"
                                    | "object_id"
                                    | "text"
                                    | "bbox"
                                    | "color"
                                    | "white_background"
                            ))
                            && matches!(
                                body["textEdit"]["action"].as_str(),
                                Some("add" | "move" | "replace" | "delete")
                            ),
                        "{INVALID}"
                    );
                    // The worker re-checks the full typed edit against the current page.
                } else {
                    // Direct lines are only used by page numbering and batch replacement.
                    // Brand-new invisible text must go through the OCR coverage checks.
                    let lines: Vec<crate::pdf::Overlay> =
                        serde_json::from_value(body["lines"].clone())?;
                    ensure!(
                        !lines.is_empty()
                            && lines.iter().all(|l| {
                                (l.visible || l.replace.is_some_and(|id| id >= 0))
                                    && !l.cover
                                    && l.angle == 0
                                    && l.color.is_none()
                            }),
                        "{INVALID}"
                    );
                }
            }
            OcrCorrect => ensure!(
                body["index"].is_u64() && body["text"].is_string(),
                "{INVALID}"
            ),
            OcrExclude => ensure!(body["excluded"].is_boolean(), "{INVALID}"),
            _ => {}
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: Op,
    body: Value,
    version: u64,
}

// The public MCP revision is independent of the worker's undoable rev.
// The additional per-grant version also catches edits to unsaved OCR drafts.
pub(crate) struct Client {
    endpoint: pipe::Endpoint,
    version: AtomicU64,
}

impl Client {
    pub(crate) fn attach(code: &str) -> Result<(Self, Value)> {
        let client = Self {
            endpoint: pipe::Endpoint::parse(code)?,
            version: AtomicU64::new(0),
        };
        let meta = client.request("info", json!({}))?;
        ensure!(
            meta["protected"] == false && meta["rev"].is_u64(),
            "{EXPIRED}"
        );
        Ok((client, meta))
    }

    pub(crate) fn request(&self, op: &str, body: Value) -> Result<Value> {
        let input = serde_json::to_vec(&json!({
            "op": op, "body": body, "version": self.version.load(Ordering::Acquire),
        }))?;
        let result = self.endpoint.request(&input)?;
        if let Some(version) = result["guiVersion"].as_u64() {
            self.version.fetch_max(version, Ordering::AcqRel);
        }
        Ok(result)
    }
}

struct Call {
    request: Request,
    until: Instant,
    start_by: Instant,
    ready: mpsc::SyncSender<()>,
    reply: mpsc::SyncSender<Result<Value>>,
    begun: bool,
}

impl Call {
    fn expired(&self) -> bool {
        Instant::now()
            >= if self.begun {
                self.until
            } else {
                self.start_by
            }
    }
}

pub(crate) struct Bridge {
    pub(crate) tab: u64,
    pub(crate) grant: u64,
    expires: Instant,
    permissions: Permissions,
    _listener: pipe::Guard,
    inbox: mpsc::Receiver<Call>,
    active: Option<Call>,
    sequence: u64,
}

impl Bridge {
    pub(crate) fn start(hwnd: usize, tab: u64, grant: u64, rights: Value) -> Result<(Self, Value)> {
        Self::start_with(tab, grant, rights, move || {
            // No request data is passed through the Windows message queue.
            unsafe { PostMessageW(hwnd as _, crate::service::WAKE, 0, 0) != 0 }
        })
    }

    fn start_with(
        tab: u64,
        grant: u64,
        rights: Value,
        wake: impl Fn() -> bool + Send + 'static,
    ) -> Result<(Self, Value)> {
        let permissions: Permissions = serde_json::from_value(rights)?;
        let expires = Instant::now() + GRANT;
        let (tx, inbox) = mpsc::sync_channel(1);
        let (listener, code) = pipe::listen(expires, move |input| {
            ensure!(Instant::now() < expires, "{EXPIRED}");
            let request: Request =
                serde_json::from_slice(input).map_err(|_| anyhow::anyhow!(INVALID))?;
            request.op.validate(permissions, &request.body)?;
            let (ready, start) = mpsc::sync_channel(1);
            let (reply, result) = mpsc::sync_channel(1);
            let until = expires.min(Instant::now() + pipe::COMMAND);
            let start_by = until.min(Instant::now() + Duration::from_secs(5));
            tx.try_send(Call {
                request,
                until,
                start_by,
                ready,
                reply,
                begun: false,
            })
            .map_err(|_| anyhow::anyhow!(BUSY))?;
            ensure!(wake(), "{BUSY}");
            // A stalled modal must not apply queued edits after a timeout.
            start
                .recv_timeout(start_by.saturating_duration_since(Instant::now()))
                .context(BUSY)?;
            result
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .context(BUSY)?
        })?;
        Ok((
            Self {
                tab,
                grant,
                permissions,
                expires,
                _listener: listener,
                inbox,
                active: None,
                sequence: 0,
            },
            json!({"code":code,"grant":grant,"seconds":GRANT.as_secs()}),
        ))
    }

    pub(crate) fn expired(&self) -> bool {
        Instant::now() >= self.expires
    }

    pub(crate) fn poll(&mut self) -> Option<Value> {
        if self.active.as_ref().is_some_and(Call::expired) {
            self.active = None;
        }
        let mut call = self.inbox.try_recv().ok()?;
        if self.active.is_some() || call.expired() {
            let _ = call.reply.send(Err(anyhow::anyhow!(BUSY)));
            return None;
        }
        self.sequence += 1;
        let op = call.request.op;
        let event = json!({
            "event":"bridgeCall","tab":self.tab,"grant":self.grant,"ticket":self.sequence,
            "op":op,"body":call.request.body.take(),"version":call.request.version,
            "changes":op.changes(),
        });
        self.active = Some(call);
        Some(event)
    }

    pub(crate) fn handle(&mut self, tab: u64, op: &str, mut body: Value) -> Result<()> {
        ensure!(
            !self.expired()
                && self.tab == tab
                && body["grant"] == self.grant
                && body["ticket"] == self.sequence,
            "{EXPIRED}"
        );
        let call = self.active.as_mut().context(EXPIRED)?;
        ensure!(!call.expired(), "{BUSY}");
        match op {
            "bridgeBegin" if !call.begun => {
                if call.ready.send(()).is_err() {
                    self.active = None;
                    bail!("{BUSY}");
                }
                call.begun = true;
            }
            "bridgeReply" if call.begun => {
                let call = self.active.take().unwrap();
                let result = self.response(call.request.op, &mut body);
                let _ = call.reply.send(result);
            }
            _ => bail!("{EXPIRED}"),
        }
        Ok(())
    }

    fn response(&self, op: Op, body: &mut Value) -> Result<Value> {
        if let Some(error) = body["error"].as_str() {
            bail!("{}", error.chars().take(1024).collect::<String>());
        }
        let mut value = body["value"].take();
        if op.meta() {
            ensure!(
                value["protected"] == false && value["rev"].is_u64(),
                "{EXPIRED}"
            );
            value["guiPermissions"] = json!(self.permissions);
            if !self.permissions.text {
                value.as_object_mut().unwrap().remove("ocrSaved");
            }
        }
        if op.meta() || op.changes() {
            ensure!(value.is_object() && body["version"].is_u64(), "{INVALID}");
            value["guiVersion"] = body["version"].take();
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_command_set_and_independent_permissions() -> Result<()> {
        let all = Permissions {
            text: true,
            images: true,
            edit: true,
        };
        for op in [
            "open",
            "drop",
            "save",
            "print",
            "imageCopy",
            "copy",
            "bridgeStart",
            "eval",
        ] {
            assert!(serde_json::from_value::<Op>(json!(op)).is_err());
        }
        let rotate = json!({"rev":1,"action":"rotate","pages":[1],"angle":90});
        Op::Pages.validate(all, &rotate)?;
        assert!(
            Op::Pages
                .validate(Permissions { edit: false, ..all }, &rotate)
                .is_err()
        );
        for (op, body) in [
            (Op::Undo, json!({})),
            (Op::Content, json!({"page":1,"rev":1,"op":"open"})),
            (Op::Pages, json!({"rev":1,"action":"insert","pages":[1]})),
            (
                Op::Pages,
                json!({"rev":1,"action":"extract","pages":[1],"path":"example.pdf"}),
            ),
            (
                Op::Image,
                json!({"rev":1,"action":"add","page":1,"bbox":[0,0,1,1]}),
            ),
            (Op::OcrApply, json!({"rev":1,"ocrState":{"manual":[]}})),
            (
                Op::Overlay,
                json!({"rev":1,"lines":[{"page":1,"text":"new","bbox":[1,2,3,4]}]}),
            ),
            (
                Op::Overlay,
                json!({"rev":1,"textEdit":{"action":"add","path":"example.txt"}}),
            ),
        ] {
            assert!(op.validate(all, &body).is_err());
        }
        let page = json!({"rev":1,"page":1});
        let text = Permissions {
            images: false,
            edit: false,
            ..all
        };
        Op::Content.validate(text, &page)?;
        assert!(Op::OcrRecognize.validate(text, &page).is_err());
        assert!(Op::Render.validate(text, &page).is_err());
        let image = Permissions {
            text: false,
            edit: false,
            ..all
        };
        Op::Render.validate(image, &page)?;
        let move_image = json!({"rev":1,"page":1,"action":"move","objectId":0,"bbox":[1,2,30,40]});
        Op::Image.validate(all, &move_image)?;
        assert!(Op::Image.validate(image, &move_image).is_err());
        assert!(
            Op::Image
                .validate(
                    Permissions {
                        images: false,
                        ..all
                    },
                    &move_image
                )
                .is_err()
        );
        assert!(Op::Ocr.validate(image, &page).is_err());
        assert!(Op::Content.validate(image, &page).is_err());
        Ok(())
    }

    #[test]
    fn real_client_binds_grant_tab_ticket_and_draft_version() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let (mut bridge, info) = Bridge::start_with(
            19,
            31,
            json!({"text":true,"images":false,"edit":true}),
            move || tx.send(()).is_ok(),
        )?;
        let worker = std::thread::spawn(move || -> Result<Client> {
            let (client, meta) = Client::attach(info["code"].as_str().unwrap())?;
            assert_eq!(meta["guiPermissions"]["images"], false);
            assert!(client.request("render", json!({"rev":5,"page":1})).is_err());
            assert!(
                client
                    .request(
                        "image",
                        json!({"rev":5,"page":1,"objectId":0,
                "action":"move","bbox":[1,2,30,40]})
                    )
                    .is_err()
            );
            assert!(client.request("save", json!({"rev":5})).is_err());
            let edit = client.request("ocrExclude", json!({"rev":5,"page":1,"excluded":true}))?;
            assert_eq!(edit["guiVersion"], 3);
            assert!(client.request("undo", json!({"rev":5})).is_err());
            Ok(client)
        });
        for (expected, version, answer) in [
            (
                "info",
                0,
                json!({"version":2,"value":{"protected":false,"rev":5}}),
            ),
            (
                "ocrExclude",
                2,
                json!({"version":3,"value":{"excluded":true}}),
            ),
            ("undo", 3, json!({"error":"競合"})),
        ] {
            rx.recv_timeout(Duration::from_secs(10))?;
            let event = bridge.poll().context("Missing UI message")?;
            assert_eq!(event["op"], expected);
            assert_eq!(event["version"], version);
            let mut response = answer;
            response["grant"] = event["grant"].clone();
            response["ticket"] = event["ticket"].clone();
            assert!(bridge.handle(18, "bridgeBegin", response.clone()).is_err());
            assert!(
                bridge
                    .handle(
                        19,
                        "bridgeBegin",
                        json!({"grant":30,"ticket":event["ticket"]})
                    )
                    .is_err()
            );
            assert!(bridge.handle(19, "bridgeReply", response.clone()).is_err());
            bridge.handle(19, "bridgeBegin", response.clone())?;
            assert!(bridge.handle(19, "bridgeBegin", response.clone()).is_err());
            bridge.handle(19, "bridgeReply", response.clone())?;
            assert!(bridge.handle(19, "bridgeReply", response).is_err());
        }
        let client = worker.join().unwrap()?;
        drop(bridge);
        assert!(client.request("info", json!({})).is_err());
        Ok(())
    }
}
