//! ui-test only. Run a second copy as a real stdio client peer while the
//! host continues pumping WebView and pipe messages. Never persist the code.
use crate::service::{Event, Request, Sender};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(crate) struct Harness(mpsc::Sender<Request>);

impl Harness {
    pub(crate) fn start(ui: Sender) -> Self {
        let (tx, rx) = mpsc::channel::<Request>();
        std::thread::spawn(move || {
            let mut peer = Peer::new();
            for request in rx {
                let output = match &mut peer {
                    Ok(peer) => peer.tool(request.body),
                    Err(err) => Err(anyhow::anyhow!("MCP test process failed: {err}")),
                };
                ui.send(Event::Reply(request.id, output));
            }
        });
        Self(tx)
    }

    pub(crate) fn call(&self, req: Request) -> Result<()> {
        self.0
            .send(req)
            .map_err(|_| anyhow::anyhow!("MCP test process closed"))
    }
}

struct Peer {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Peer {
    fn new() -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--mcp", "--allow-gui", "--allow-text", "--allow-images"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut peer = Self {
            input: child.stdin.take().context("MCP stdin")?,
            output: BufReader::new(child.stdout.take().context("MCP stdout")?),
            child,
            next: 0,
        };
        let hello = peer.rpc(
            "initialize",
            json!({
                "protocolVersion":"2025-11-25","capabilities":{},
                "clientInfo":{"name":"PdfEditor-ui-test","version":"1"}
            }),
        )?;
        ensure!(hello["capabilities"]["tools"].is_object(), "Missing tools");
        peer.write(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(peer)
    }

    fn write(&mut self, value: Value) -> Result<()> {
        writeln!(self.input, "{value}")?;
        self.input.flush()?;
        Ok(())
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        self.write(json!({"jsonrpc":"2.0","method":method,"id":self.next,"params":params}))?;
        loop {
            let mut line = String::new();
            ensure!(self.output.read_line(&mut line)? != 0, "Unexpected MCP EOF");
            let mut message: Value = serde_json::from_str(&line)?;
            if message["id"].is_null() && message["method"].is_string() {
                continue;
            }
            ensure!(
                message["id"] == self.next && message["result"].is_object(),
                "Invalid MCP response #{}",
                self.next
            );
            return Ok(message["result"].take());
        }
    }

    fn tool(&mut self, mut request: Value) -> Result<Value> {
        let name = request["name"]
            .as_str()
            .context("MCP test command")?
            .to_owned();
        ensure!(
            matches!(
                name.as_str(),
                "pdf_attach_gui"
                    | "pdf_info"
                    | "pdf_render"
                    | "pdf_text"
                    | "pdf_search"
                    | "pdf_text_edit"
                    | "pdf_ocr"
                    | "pdf_ocr_list"
                    | "pdf_ocr_clear"
                    | "pdf_ocr_exclude"
                    | "pdf_ocr_correct"
                    | "pdf_ocr_apply"
                    | "pdf_page_edit"
                    | "pdf_undo"
                    | "pdf_redo"
                    | "pdf_close"
            ),
            "Unsupported test command"
        );
        let result = self.rpc(
            "tools/call",
            json!({
                "name":name, "arguments":request["arguments"].take()
            }),
        )?;
        let data = &result["structuredContent"];
        // Only status, IDs and counters cross this test interface.
        Ok(json!({
            "ok":result["isError"] != true,
            "count":data["count"],
            "document_id":data["document_id"], "revision":data["revision"],"error":data["code"],
            "hasImage":result["content"].as_array().is_some_and(|items| items.iter().any(|item|
                item["type"] == "image" && item["data"].as_str().is_some_and(|s| s.starts_with("iVBOR")))),
        }))
    }
}
