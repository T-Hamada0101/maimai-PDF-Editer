use crate::{
    config,
    service::{Event, Request, Sender},
};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::mpsc;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{HSTRING, Interface, PCWSTR, PWSTR},
};

#[cfg(feature = "ui-test")]
pub fn trace(message: &str) {
    use std::io::Write;
    use std::{
        sync::{Mutex, OnceLock},
        time::Instant,
    };
    static BEGIN: OnceLock<Instant> = OnceLock::new();
    // The UI and reader threads can report at once. Keep each timing
    // record intact even when writeln! sends it in several writes.
    static LOG: Mutex<()> = Mutex::new(());
    let _guard = LOG.lock().unwrap_or_else(|error| error.into_inner());
    let elapsed = BEGIN.get_or_init(Instant::now).elapsed().as_millis();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(config::profile().join("events.log"))
    {
        let _ = writeln!(
            file,
            "{elapsed:>7} ms  {}",
            message.chars().take(180).collect::<String>()
        );
    }
}

pub struct Browser {
    pub controller: ICoreWebView2Controller,
    web: ICoreWebView2,
    shared: Option<(ICoreWebView2Environment12, ICoreWebView2_17)>,
}

struct Mapping(ICoreWebView2SharedBuffer);
impl Drop for Mapping {
    fn drop(&mut self) {
        // PostSharedBufferToScript hands JS an independent view. The host
        // must close its own mapping on success and on every failure path.
        unsafe {
            let _ = self.0.Close();
        }
    }
}
impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}

fn source() -> String {
    #[cfg(feature = "ui-test")]
    let tests = concat!(
        include_str!("../tests/ui.js"),
        "\n",
        include_str!("../tests/ocr-save.js"),
        "\n",
        include_str!("../tests/ocr-regressions.js"),
        "\n",
        include_str!("../tests/print-only.js"),
        "\n",
        include_str!("../tests/performance.js"),
        "\n",
        include_str!("../tests/navigation.js"),
        "\n",
        include_str!("../tests/export-ocr.js"),
        "\n",
        include_str!("../tests/layout-ui.js"),
        "\n",
        include_str!("../tests/tabs.js"),
        "\n",
        include_str!("../tests/gui-bridge.js")
    );
    #[cfg(not(feature = "ui-test"))]
    let tests = "";
    include_str!("../ui/index.html")
        .replace("@PRODUCT_NAME@", crate::config::TITLE)
        .replace("/*APP_CSS*/", include_str!("../ui/app.css"))
        .replace("<!--ICONS-->", include_str!("../ui/icons.svg"))
        .replace(
            "/*TABS_JS*/",
            concat!(
                include_str!("../ui/tabs.js"),
                "\n",
                include_str!("../ui/preview.js")
            ),
        )
        .replace("/*APP_JS*/", include_str!("../ui/app.js"))
        .replace("/*SAFETY_JS*/", include_str!("../ui/safety.js"))
        .replace("/*GUI_BRIDGE_JS*/", include_str!("../ui/gui-bridge.js"))
        .replace("/*NAVIGATION_JS*/", include_str!("../ui/navigation.js"))
        .replace("/*OCR_JS*/", include_str!("../ui/ocr.js"))
        .replace("/*OCR_SAVE_JS*/", include_str!("../ui/ocr-save.js"))
        .replace("/*BACKGROUND_JS*/", include_str!("../ui/background.js"))
        .replace("/*EDIT_JS*/", include_str!("../ui/edit.js"))
        .replace("/*OBJECTS_JS*/", include_str!("../ui/objects.js"))
        .replace("/*EXPORT_JS*/", include_str!("../ui/export.js"))
        .replace("/*PRINT_ONLY_JS*/", include_str!("../ui/print-only.js"))
        .replace("/*UI_TEST*/", tests)
}

// Read paths only from native WebView2 File objects. A regular JSON message
// cannot pass a path to the PDF engine.
fn dropped_files(
    args: &ICoreWebView2WebMessageReceivedEventArgs,
) -> Result<Vec<std::path::PathBuf>> {
    unsafe {
        let objects = args
            .cast::<ICoreWebView2WebMessageReceivedEventArgs2>()?
            .AdditionalObjects()?;
        let mut count = 0;
        objects.Count(&mut count)?;
        let mut paths = Vec::new();
        for i in 0..count {
            let file = objects.GetValueAtIndex(i)?.cast::<ICoreWebView2File>()?;
            let mut path = PWSTR::null();
            file.Path(&mut path)?;
            paths.push(std::path::PathBuf::from(
                CoTaskMemPWSTR::from(path).to_string(),
            ));
        }
        Ok(paths)
    }
}

pub struct PendingEnvironment(mpsc::Receiver<windows::core::Result<ICoreWebView2Environment>>);

impl Browser {
    // Start on the host STA before creating the native window. Keep pumping
    // callbacks on this same thread once the window and PDF bridge are ready.
    pub fn begin() -> Result<PendingEnvironment> {
        let profile = config::profile().join("WebView2");
        std::fs::create_dir_all(&profile)?;
        let folder = HSTRING::from(profile.as_os_str());
        let (sender, receiver) = mpsc::channel();
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |code, env| {
                let _ = sender.send(
                    code.and_then(|_| env.ok_or_else(|| windows::core::Error::from(E_POINTER))),
                );
                Ok(())
            }));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &handler)
        }
        .context("Microsoft Edge WebView2 ランタイムを確認してください。")?;
        Ok(PendingEnvironment(receiver))
    }

    pub fn new(parent: HWND, events: Sender, pending: PendingEnvironment) -> anyhow::Result<Self> {
        let html = source();
        let env = webview2_com::wait_with_pump(pending.0)?
            .context("Microsoft Edge WebView2 ランタイムを確認してください。")?;
        let shared_env = env.cast::<ICoreWebView2Environment12>().ok();
        let (sender, receiver) = mpsc::channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                env.CreateCoreWebView2Controller(parent, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |code, controller| {
                code?;
                let _ =
                    sender.send(controller.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                Ok(())
            }),
        )?;
        let controller = receiver.recv()??;
        // SAFETY: The controller, callbacks and message pump live exclusively on the STA.
        unsafe {
            let web = controller.CoreWebView2()?;
            let settings = web.Settings()?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(true)?;
            if let Ok(v) = settings.cast::<ICoreWebView2Settings3>() {
                v.SetAreBrowserAcceleratorKeysEnabled(false)?;
            }
            if let Ok(v) = settings.cast::<ICoreWebView2Settings4>() {
                v.SetIsGeneralAutofillEnabled(false)?;
                v.SetIsPasswordAutosaveEnabled(false)?;
            }
            if let Ok(v) = settings.cast::<ICoreWebView2Settings5>() {
                v.SetIsPinchZoomEnabled(false)?;
            }
            if let Ok(v) = settings.cast::<ICoreWebView2Settings6>() {
                v.SetIsSwipeNavigationEnabled(false)?;
            }
            // Let the windowed WebView route CSS app-region:drag gestures to
            // the OS. Native non-client support enables smooth dragging and snapping.
            if let Ok(v) = settings.cast::<ICoreWebView2Settings9>() {
                let _ = v.SetIsNonClientRegionSupportEnabled(true);
                #[cfg(feature = "ui-test")]
                {
                    let mut enabled = windows::core::BOOL::default();
                    v.IsNonClientRegionSupportEnabled(&mut enabled)?;
                    trace(&format!(
                        "Native caption regions enabled={}",
                        enabled.as_bool()
                    ));
                }
            }
            if let Ok(v) = controller.cast::<ICoreWebView2Controller4>() {
                v.SetAllowExternalDrop(true)?;
            }
            let mut token = 0;
            #[cfg(feature = "ui-test")]
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(|_, _| {
                    trace("NavigationCompleted");
                    Ok(())
                })),
                &mut token,
            )?;
            // NavigateToString is reported as a data URL at NavigationStarting. Only
            // allow our own compiled HTML. The final document origin is about:blank.
            let data_url = std::sync::Arc::new(format!(
                "data:text/html;charset=utf-8;base64,{}",
                STANDARD.encode(html.as_bytes())
            ));
            let allowed = data_url.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut uri = PWSTR::null();
                        a.Uri(&mut uri)?;
                        let address = CoTaskMemPWSTR::from(uri).to_string();
                        #[cfg(feature = "ui-test")]
                        trace("Navigating");
                        if address != "about:blank" && address != allowed.as_str() {
                            a.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Source(&mut uri)?;
                        let origin = CoTaskMemPWSTR::from(uri).to_string();
                        if origin != "about:blank" && origin != data_url.as_str() {
                            return Ok(());
                        }
                        let mut raw = PWSTR::null();
                        args.WebMessageAsJson(&mut raw)?;
                        let text = CoTaskMemPWSTR::from(raw).to_string();
                        #[cfg(feature = "ui-test")]
                        if let Ok(meta)=serde_json::from_str::<Value>(&text){
                            trace(&format!("Request {} {}",meta["id"],meta["op"]));
                        }
                        if text.len() <= 16 * 1024 * 1024 {
                            match serde_json::from_str::<Request>(&text) {
                                Ok(mut req) => {
                                    if req.op=="drop" {
                                        match dropped_files(&args) {
                                            Ok(paths)=>req.files=paths,
                                            Err(error)=>{
                                                events.send(Event::Reply(req.id,Err(error.context(
                                                    "ドロップしたファイルを取得できません。「開く」をお使いください。"))));
                                                return Ok(());
                                            }
                                        }
                                    }
                                    events.send(Event::Call(req));
                                },
                                Err(err) => {
                                    if let Ok(v) = serde_json::from_str::<Value>(&text)
                                        && let Some(id) = v["id"].as_u64()
                                    {
                                        events.send(Event::Reply(
                                            id,
                                            Err(anyhow::anyhow!(
                                                "操作内容を確認してください。{err}"
                                            )),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            controller.SetIsVisible(true)?;
            let shared = shared_env.zip(web.cast::<ICoreWebView2_17>().ok());
            let app = Self {
                web,
                controller,
                shared,
            };
            app.resize(parent)?;
            app.web.NavigateToString(&HSTRING::from(html))?;
            #[cfg(feature = "ui-test")]
            trace("NavigateToString");
            Ok(app)
        }
    }
    pub fn visible(&self, active: bool) {
        // A hidden, initialized WebView can return without loading HTML or
        // re-creating the runtime. Do not suspend OCR or print jobs.
        unsafe {
            let _ = self.controller.SetIsVisible(active);
            if let Ok(view) = self.web.cast::<ICoreWebView2_19>() {
                let level = if active {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                };
                let _ = view.SetMemoryUsageTargetLevel(level);
            }
        }
    }
    pub fn resize(&self, parent: HWND) -> Result<()> {
        let mut rect = RECT::default();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetClientRect(parent, &mut rect)?;
            self.controller.SetBounds(rect)?;
        }
        Ok(())
    }
    pub fn shared_preview(&self) -> bool {
        self.shared.is_some()
    }
    fn post_preview(&self, id: u64, png: &[u8]) -> Result<()> {
        let (env, web) = self
            .shared
            .as_ref()
            .context("Shared previews unavailable")?;
        let info = HSTRING::from(format!(r#"{{"preview":{id}}}"#));
        // SAFETY: The service bounds and validates the PNG. The newly created
        // mapping is exactly that size and is private until this copy completes.
        // Only the compiled main frame is given a read-only view of these bytes.
        unsafe {
            let mapping = Mapping(env.CreateSharedBuffer(png.len() as u64)?);
            let mut dst = std::ptr::null_mut();
            let mut len = 0;
            mapping.0.Size(&mut len)?;
            mapping.0.Buffer(&mut dst)?;
            anyhow::ensure!(len == png.len() as u64 && !dst.is_null());
            std::ptr::copy_nonoverlapping(png.as_ptr(), dst, png.len());
            web.PostSharedBufferToScript(
                &mapping.0,
                COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
                &info,
            )?;
        }
        Ok(())
    }
    pub fn preview(&self, id: u64, png: &[u8]) -> Result<()> {
        if self.post_preview(id, png).is_err() {
            // Mapping allocation or posting can fail on low-memory machines.
            return self.reply(id, Ok(crate::service::preview_url(png)));
        }
        #[cfg(feature = "ui-test")]
        trace(&format!("Reply {id} shared PNG {}", png.len()));
        Ok(())
    }
    pub fn post(&self, value: &Value) -> Result<()> {
        let text = serde_json::to_string(value)?;
        self.post_json(&text)
    }
    pub fn post_json(&self, text: &str) -> Result<()> {
        unsafe {
            self.web.PostWebMessageAsJson(&HSTRING::from(text))?;
        }
        Ok(())
    }
    pub fn reply(&self, id: u64, result: Result<Value>) -> Result<()> {
        #[cfg(feature = "ui-test")]
        trace(&format!("Reply {id} {:?}", result.as_ref().err()));
        let mut reply = json!({"id":id});
        match result {
            Ok(value) => reply["value"] = value,
            Err(err) => reply["error"] = Value::String(format!("{err:#}")),
        }
        self.post(&reply)
    }
    // Test-only file input for Explorer-style drops. Chromium constructs
    // real File objects from the runner's arguments, never from JS paths.
    #[cfg(feature = "ui-test")]
    pub fn test_tab_files(&self) -> Result<()> {
        let call = |method: &'static str, params: Value| -> Result<Value> {
            let web = self.web.clone();
            let (tx, rx) = mpsc::channel();
            CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    web.CallDevToolsProtocolMethod(
                        &HSTRING::from(method),
                        &HSTRING::from(params.to_string()),
                        &handler,
                    )
                    .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |code, data| {
                    code?;
                    let _ = tx.send(data);
                    Ok(())
                }),
            )?;
            Ok(serde_json::from_str(&rx.recv()?)?)
        };
        let doc = call("DOM.getDocument", json!({"depth":0}))?;
        let node = call(
            "DOM.querySelector",
            json!({
                "nodeId":doc["root"]["nodeId"], "selector":"#tabTestInput"
            }),
        )?;
        let paths: Vec<_> = std::env::args_os()
            .skip(1)
            .map(std::path::PathBuf::from)
            .collect();
        call(
            "DOM.setFileInputFiles",
            json!({"nodeId":node["nodeId"], "files":paths}),
        )?;
        Ok(())
    }
    #[cfg(feature = "ui-test")]
    pub fn capture(&self, name: &str) -> Result<()> {
        use windows::Win32::{System::Com::*, UI::Shell::SHCreateStreamOnFileW};
        anyhow::ensure!(
            !name.is_empty()
                && name.len() < 50
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        );
        let path = config::profile().join(format!("ui-{name}.png"));
        let stream = unsafe {
            SHCreateStreamOnFileW(
                &HSTRING::from(path.as_os_str()),
                (STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE).0,
            )?
        };
        let web = self.web.clone();
        CapturePreviewCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                web.CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream,
                    &handler,
                )
                .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(|code| code),
        )?;
        Ok(())
    }
}
