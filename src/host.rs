use crate::{
    browser::Browser,
    dialogs::{self, wide},
    gui_bridge::Bridge,
    printer,
    service::{self, Event, Request, Sender},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc,
};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, ICoreWebView2Controller,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
const CLASS: &str = crate::config::WINDOW_CLASS;
const TITLE: &str = crate::config::TITLE;
const FRAME_STYLE: WINDOW_STYLE =
    WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const STARTUP_TIMER: usize = 0x534e;
thread_local! {
    static CONTROLLER: RefCell<Option<ICoreWebView2Controller>>=const {RefCell::new(None)};
    static EVENTS: RefCell<Option<Sender>>=const {RefCell::new(None)};
    static MOVING: Cell<bool>=const {Cell::new(false)};
    static MINIMIZED: Cell<bool>=const {Cell::new(false)};
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Do not hold a RefCell borrow across COM calls that may pump messages.
    let controller = || CONTROLLER.with(|c| c.borrow().clone());
    let send = |event| {
        if let Some(sender) = EVENTS.with(|e| e.borrow().clone()) {
            sender.send(event);
        }
    };
    unsafe {
        match msg {
            WM_GETMINMAXINFO if l != 0 => {
                let info = &mut *(l as *mut MINMAXINFO);
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut m = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut m) != 0 {
                    let scale = GetDpiForWindow(hwnd).max(96) as i32;
                    let ww = m.rcWork.right - m.rcWork.left;
                    let wh = m.rcWork.bottom - m.rcWork.top;
                    info.ptMaxPosition.x = m.rcWork.left - m.rcMonitor.left;
                    info.ptMaxPosition.y = m.rcWork.top - m.rcMonitor.top;
                    info.ptMaxSize.x = ww;
                    info.ptMaxSize.y = wh;
                    info.ptMinTrackSize.x = ww.min(920 * scale / 96);
                    info.ptMinTrackSize.y = wh.min(620 * scale / 96);
                }
                return 0;
            }
            WM_DPICHANGED if l != 0 => {
                let r = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                return 0;
            }
            WM_SIZE => {
                let minimized = w == SIZE_MINIMIZED as usize;
                if MINIMIZED.replace(minimized) != minimized && IsWindowVisible(hwnd) != 0 {
                    send(Event::Visibility(!minimized));
                }
                if let Some(c) = controller() {
                    let mut rect = windows::Win32::Foundation::RECT::default();
                    if windows::Win32::UI::WindowsAndMessaging::GetClientRect(
                        windows::Win32::Foundation::HWND(hwnd),
                        &mut rect,
                    )
                    .is_ok()
                    {
                        let _ = c.SetBounds(rect);
                    }
                }
                return 0;
            }
            WM_SETFOCUS => {
                if let Some(c) = controller() {
                    let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
            WM_ENTERSIZEMOVE => MOVING.set(true),
            WM_MOVE if MOVING.get() => return 0,
            WM_MOVE | WM_EXITSIZEMOVE => {
                MOVING.set(false);
                if let Some(c) = controller() {
                    let _ = c.NotifyParentWindowPositionChanged();
                }
            }
            WM_CLOSE => {
                send(Event::Close);
                return 0;
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
fn window() -> Result<HWND> {
    let class = wide(CLASS);
    unsafe {
        let instance = GetModuleHandleW(null());
        let icon = LoadIconW(instance, 101usize as *const u16);
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            lpszClassName: class.as_ptr(),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: icon,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "ウィンドウを登録できません。");
        let mut work = RECT::default();
        ensure!(
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) != 0,
            "表示領域を取得できません。"
        );
        let scale = GetDpiForSystem() as i32;
        let (w, h) = (work.right - work.left, work.bottom - work.top);
        let (cw, ch) = (
            (1376 * scale / 96 + 16).min(w),
            (888 * scale / 96 + 16).min(h),
        );
        #[cfg(feature = "ui-test")]
        let (cw, ch) = if let Ok(size) = std::env::var("PDF_EDITOR_TEST_SIZE") {
            let (x, y) = size
                .split_once('x')
                .context("テスト用ウィンドウサイズが不正です。")?;
            (
                x.parse::<i32>()?.clamp(920, 2304) * scale / 96 + 16,
                y.parse::<i32>()?.clamp(620, 1600) * scale / 96 + 16,
            )
        } else {
            (cw, ch)
        };
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide(TITLE).as_ptr(),
            FRAME_STYLE,
            work.left + (w - cw) / 2,
            work.top + (h - ch) / 2,
            cw,
            ch,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        ensure!(!hwnd.is_null(), "ウィンドウを作成できません。");
        Ok(hwnd)
    }
}

struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        CONTROLLER.with(|c| {
            c.borrow_mut().take();
        });
        EVENTS.with(|e| {
            e.borrow_mut().take();
        });
        unsafe {
            CoUninitialize();
        }
    }
}

struct Host {
    hwnd: HWND,
    browser: Browser,
    sender: Sender,
    sessions: HashMap<u64, service::Service>,
    bridge: Option<Bridge>,
    #[cfg(feature = "ui-test")]
    bridge_test: Option<crate::gui_bridge::check::Harness>,
    startup: Option<Result<service::Service>>,
    initialized: bool,
}
impl Host {
    fn poll_bridge(&mut self) -> Result<()> {
        let Some(bridge) = &mut self.bridge else {
            return Ok(());
        };
        if bridge.expired()
            || self
                .sessions
                .get(&bridge.tab)
                .is_none_or(service::Service::protected)
        {
            let event = json!({"event":"bridgeEnd","grant":bridge.grant});
            self.bridge = None;
            return self.browser.post(&event);
        }
        if let Some(event) = bridge.poll() {
            self.browser.post(&event)?;
        }
        Ok(())
    }

    fn session(&self, tab: u64) -> Result<&service::Service> {
        self.sessions.get(&tab).context("文書は閉じられました。")
    }

    fn dialog(&self, r: &mut Request, kind: &str) -> Result<bool> {
        #[cfg(feature = "ui-test")]
        if std::env::var("PDF_EDITOR_TEST_CASE")
            .is_ok_and(|name| name == "ocr-save" || name.starts_with("ocr-check-"))
        {
            // No JS-supplied paths. Keep all outputs in a fresh test profile.
            let dir = crate::config::profile();
            let partial = dir.join("partial.pdf");
            let full = dir.join("full.pdf");
            if kind == "pdf" && r.op == "save" {
                if r.body["testCancel"] == true {
                    return Ok(false);
                }
                let file = if r.body["testFail"] == true {
                    dir.join("missing").join("failed.pdf")
                } else if r.body["testPlain"] == true {
                    dir.join("plain.pdf")
                } else if partial.exists() {
                    full
                } else {
                    partial
                };
                r.output = Some(crate::output::Output::new(file));
                return Ok(true);
            }
            if kind == "open" && r.op == "open" {
                r.files = vec![if full.exists() { full } else { partial }];
                return Ok(true);
            }
        }
        #[cfg(feature = "ui-test")]
        if kind == "open"
            && r.op == "open"
            && (crate::checks::print_test()
                || matches!(
                    std::env::var("PDF_EDITOR_TEST_CASE").as_deref(),
                    Ok("full" | "background" | "tabs" | "gui-bridge")
                ))
        {
            // Reopen the exact PDF supplied to this test, never a JS path.
            let file = std::env::args_os()
                .nth(1)
                .map(PathBuf::from)
                .context("Missing test source")?;
            r.files = vec![std::path::absolute(file)?];
            return Ok(true);
        }
        #[cfg(feature = "ui-test")]
        if matches!(kind, "html" | "pptx" | "txt")
            && r.op == "prepareExport"
            && matches!(
                std::env::var("PDF_EDITOR_TEST_CASE").as_deref(),
                Ok("export-ocr" | "layout-export" | "ocr-check-cache")
            )
        {
            r.output = Some(crate::output::Output::new(
                crate::config::profile().join(format!("export-{}.{kind}", r.id)),
            ));
            return Ok(true);
        }
        #[cfg(feature = "ui-test")]
        if matches!(kind, "txt" | "html" | "zip" | "docx" | "xlsx" | "pptx")
            && r.op == "prepareExport"
            && matches!(
                std::env::var("PDF_EDITOR_TEST_CASE").as_deref(),
                Ok("mixed-tech" | "mixed-figure")
            )
        {
            let name = match kind {
                "txt" => "image-text.txt",
                "zip" if r.body["format"] == "txt" => "omitted.zip",
                "zip" => "pictures.zip",
                "docx" => "pictures.docx",
                "xlsx" => "pictures.xlsx",
                "html" if r.body["layout"] == "preserve" => "positioned.html",
                "pptx" => "positioned.pptx",
                _ => "pictures.html",
            };
            r.output = Some(crate::output::Output::new(
                crate::config::profile().join(name),
            ));
            return Ok(true);
        }
        let suggestion = r.body["suggestion"].as_str().unwrap_or("文書_編集");
        match dialogs::pick(self.hwnd, kind, suggestion)? {
            Some(dialogs::Selection::Open(path)) => r.files = vec![path],
            Some(dialogs::Selection::Save(target)) => r.output = Some(target),
            None => return Ok(false),
        }
        Ok(true)
    }
    fn dispatch(&mut self, mut r: Request) -> Result<Option<Value>> {
        let yes = Some(Value::Bool(true));
        let cancel = Some(Value::Null);
        // Resolve permissions and output tickets against the originating tab,
        // even when another document has the same revision or file name.
        let tab = r.tab;
        let protected = self
            .sessions
            .get(&tab)
            .is_some_and(service::Service::protected);
        if protected {
            ensure!(
                !matches!(r.op.as_str(), "save" | "textFile" | "prepareExport")
                    && !(r.op == "pages" && r.body["action"] == "extract")
                    && !(r.op == "print" && r.body["queue"] == printer::PDF_QUEUE),
                "保護された文書は保存・書き出しできません。"
            );
        }
        match r.op.as_str() {
            "bridgeStart" => {
                ensure!(self.bridge.is_none(), "別のタブが AI 連携中です。");
                ensure!(
                    !self.session(tab)?.protected(),
                    "保護された文書は AI 連携できません。"
                );
                let (bridge, info) =
                    Bridge::start(self.hwnd as usize, tab, r.id, r.body["permissions"].take())?;
                self.bridge = Some(bridge);
                return Ok(Some(info));
            }
            "bridgeStop" => {
                if self
                    .bridge
                    .as_ref()
                    .is_some_and(|s| s.tab == tab && r.body["grant"] == s.grant)
                {
                    self.bridge = None;
                }
                return Ok(yes);
            }
            "bridgeBegin" | "bridgeReply" => {
                ensure!(
                    !self.session(tab)?.protected(),
                    "保護された文書は AI 連携できません。"
                );
                self.bridge
                    .as_mut()
                    .context("AI 連携が終了しました。")?
                    .handle(tab, &r.op, r.body)?;
                return Ok(yes);
            }
            "ready" => {
                self.initialized = true;
                unsafe {
                    KillTimer(self.hwnd, STARTUP_TIMER);
                }
                let mut data = json!({"version":env!("CARGO_PKG_VERSION"),"startup":self.startup.is_some(),
                        "product":TITLE,"original":crate::config::ORIGINAL,"copyright":crate::config::COPYRIGHT});
                #[cfg(feature = "ui-test")]
                {
                    data["test"] = json!(std::env::var("PDF_EDITOR_TEST_CASE").unwrap_or_default());
                }
                data["engine"] = json!("PDFium 8196  /  reader-ocr 1.5.17");
                data["sharedPreview"] = json!(self.browser.shared_preview());
                data["askAutoOCR"] = json!(
                    std::fs::read(crate::config::profile().join("ocr-save-prompt.txt"))
                        .as_deref()
                        .ok()
                        != Some(b"off")
                );
                return Ok(Some(data));
            }
            "askAutoOCR" => {
                let ask = r.body["enabled"]
                    .as_bool()
                    .context("確認設定が不正です。")?;
                std::fs::write(
                    crate::config::profile().join("ocr-save-prompt.txt"),
                    if ask { "on" } else { "off" },
                )
                .context("自動OCRの確認設定を保存できません。")?;
                return Ok(yes);
            }
            "startup" => {
                let Some(service) = self.startup.take() else {
                    return Ok(cancel);
                };
                ensure!(
                    !self.sessions.contains_key(&tab),
                    "このタブには文書が開かれています。"
                );
                self.sessions.insert(tab, service?);
            }
            "caption" => {
                // A descriptive taskbar and Alt+Tab label, with no directory name.
                let file = r.body["file"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(255)
                    .collect::<String>();
                let caption = if file.is_empty() {
                    TITLE.into()
                } else {
                    format!("{file}  -  {TITLE}")
                };
                unsafe {
                    SetWindowTextW(self.hwnd, wide(&caption).as_ptr());
                }
                return Ok(yes);
            }
            "minimize" => {
                unsafe {
                    ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                return Ok(yes);
            }
            "maximize" => {
                unsafe {
                    ShowWindow(
                        self.hwnd,
                        if IsZoomed(self.hwnd) == 0 {
                            SW_MAXIMIZE
                        } else {
                            SW_RESTORE
                        },
                    );
                }
                return Ok(yes);
            }
            "quit" => {
                unsafe {
                    PostQuitMessage(0);
                }
                return Ok(yes);
            }
            "open" | "drop" => {
                ensure!(
                    !self.sessions.contains_key(&tab),
                    "新しいタブで開いてください。"
                );
                if r.op == "open" && !self.dialog(&mut r, "open")? {
                    return Ok(cancel);
                }
            }
            "close" => {
                // Serialize disposal behind in-flight reads. If the queue
                // is full, keep the live session so the user can retry.
                if let Some(session) = self.sessions.get(&tab) {
                    session.submit(r)?;
                    if self.bridge.as_ref().is_some_and(|s| s.tab == tab) {
                        self.bridge = None;
                    }
                    self.sessions.remove(&tab);
                    return Ok(None);
                }
                return Ok(yes);
            }
            "save" => {
                if !self.dialog(&mut r, "pdf")? {
                    return Ok(cancel);
                }
            }
            "pages" => {
                let kind = match r.body["action"].as_str() {
                    Some("insert") => Some("insert"),
                    Some("extract") => Some("pdf"),
                    _ => None,
                };
                if let Some(kind) = kind
                    && !self.dialog(&mut r, kind)?
                {
                    return Ok(cancel);
                }
            }
            "image" => {
                if matches!(r.body["action"].as_str(), Some("add" | "replace"))
                    && !self.dialog(&mut r, "image")?
                {
                    return Ok(cancel);
                }
            }
            "prepareExport" | "textFile" => {
                let fmt = crate::export::extension(&r.op, &r.body)?;
                if !self.dialog(&mut r, fmt)? {
                    return Ok(cancel);
                }
            }
            "cancelPrint" => {
                self.session(tab)?.cancel();
                return Ok(yes);
            }
            "print" => {
                let queue = r.body["queue"]
                    .as_str()
                    .context("プリンターを選択してください。")?;
                #[cfg(feature = "ui-test")]
                if protected && crate::checks::print_test() && queue.starts_with("test-") {
                    self.session(tab)?.submit(r)?;
                    return Ok(None);
                }
                if queue == printer::PDF_QUEUE {
                    if !self.dialog(&mut r, "pdf")? {
                        return Ok(cancel);
                    }
                } else {
                    let opts: crate::layout::Settings =
                        serde_json::from_value(r.body["options"].clone())?;
                    let mut prompt = format!(
                        "「{queue}」に {} 部送信します。\n印刷を開始しますか？",
                        opts.copies
                    );
                    if protected {
                        prompt.push_str(
                            "\n\n印刷用の一時変更は、印刷後またはキャンセル時に破棄されます。",
                        );
                    }
                    if dialogs::message(
                        self.hwnd,
                        "印刷の確認",
                        &prompt,
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    ) != IDYES
                    {
                        if !protected {
                            return Ok(cancel);
                        }
                        r.op = "discardPrint".into();
                    }
                }
            }
            #[cfg(feature = "ui-test")]
            "test" => {
                let stage = r.body["stage"].as_str().unwrap_or_default();
                crate::browser::trace(stage);
                if stage.starts_with("fail") {
                    bail!("{stage}")
                }
                if stage == "bridge-tool"
                    && std::env::var("PDF_EDITOR_TEST_CASE").as_deref() == Ok("gui-bridge")
                {
                    let peer = self.bridge_test.get_or_insert_with(|| {
                        crate::gui_bridge::check::Harness::start(self.sender.clone())
                    });
                    peer.call(r)?;
                    return Ok(None);
                }
                if std::env::var("PDF_EDITOR_TEST_CASE").as_deref() == Ok("tabs") {
                    if stage == "tab-files" {
                        self.browser.test_tab_files()?;
                        return Ok(yes);
                    }
                    if stage == "tab-count" {
                        return Ok(Some(json!(self.sessions.len())));
                    }
                }
                if stage == "save-test"
                    && matches!(
                        std::env::var("PDF_EDITOR_TEST_CASE").as_deref(),
                        Ok("all-ocr" | "mixed-tech" | "mixed-figure" | "mixed-all")
                    )
                {
                    r.op = "save".into();
                    r.body = json!({});
                    r.output = Some(crate::output::Output::new(
                        crate::config::profile().join("all-ocr.pdf"),
                    ));
                    self.session(tab)?.submit(r)?;
                    return Ok(None);
                }
                if stage == "virtual-test"
                    && std::env::var("PDF_EDITOR_TEST_CASE").as_deref() == Ok("virtual")
                {
                    // This feature cannot address a physical printer or use a path from JavaScript.
                    r.op = "print".into();
                    r.body = json!({"queue":printer::PDF_QUEUE,"options":{"mode":"booklet","right":false,"color":false,"copies":1}});
                    r.output = Some(crate::output::Output::new(
                        crate::config::profile().join("virtual-booklet.pdf"),
                    ));
                    self.session(tab)?.submit(r)?;
                    return Ok(None);
                }
                if stage == "done" {
                    unsafe {
                        PostQuitMessage(0);
                    }
                } else if let Some(name) = stage.strip_prefix("capture-") {
                    self.browser.capture(name)?;
                }
                return Ok(yes);
            }
            "openLatestRelease" if TITLE == crate::config::ORIGINAL => {
                // Only the fixed public release URL may cross this boundary.
                use windows::Win32::UI::{
                    Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL,
                };
                use windows::core::{HSTRING, PCWSTR};
                const URL: &str =
                    "https://github.com/T-Hamada0101/maimai-PDF-Editer/releases/latest";
                let result = unsafe {
                    ShellExecuteW(
                        Some(windows::Win32::Foundation::HWND(self.hwnd)),
                        PCWSTR::null(),
                        &HSTRING::from(URL),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    )
                };
                return Ok(Some(json!({"opened": result.0 as isize > 32, "url": URL})));
            }
            "notices" => return Ok(Some(json!(crate::config::notices()))),
            _ => {}
        }
        if matches!(r.op.as_str(), "open" | "drop")
            && let std::collections::hash_map::Entry::Vacant(entry) = self.sessions.entry(tab)
        {
            entry.insert(service::Service::start(self.sender.clone(), None)?);
        }
        self.session(tab)?.submit(r)?;
        Ok(None)
    }
    fn run(&mut self, rx: mpsc::Receiver<Event>) -> Result<()> {
        let mut msg = MSG::default();
        unsafe {
            SetTimer(self.hwnd, STARTUP_TIMER, 30_000, None);
        }
        loop {
            match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
                -1 => return Err(std::io::Error::last_os_error().into()),
                0 => break,
                _ if msg.message == WM_TIMER
                    && msg.hwnd == self.hwnd
                    && msg.wParam == STARTUP_TIMER
                    && !self.initialized =>
                {
                    bail!(
                        "画面を開始できません。Microsoft Edge WebView2 ランタイムを確認してください。"
                    )
                }
                _ => unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                },
            }
            while let Ok(event) = rx.try_recv() {
                match event {
                    Event::Visibility(show) => self.browser.visible(show),
                    Event::Close => {
                        if self.initialized {
                            self.browser.post(&json!({"event":"close"}))?
                        } else {
                            unsafe {
                                PostQuitMessage(0);
                            }
                        }
                    }
                    Event::Call(r) => {
                        let id = r.id;
                        #[cfg(feature = "ui-test")]
                        let test = r.op == "test";
                        match self.dispatch(r) {
                            Ok(None) => {}
                            Ok(Some(data)) => self.browser.reply(id, Ok(data))?,
                            Err(err) => {
                                #[cfg(feature = "ui-test")]
                                if test {
                                    return Err(err);
                                }
                                self.browser.reply(id, Err(err))?
                            }
                        }
                    }
                    Event::Reply(id, result) => self.browser.reply(id, result)?,
                    Event::Preview(id, png) => self.browser.preview(id, &png)?,
                    Event::Progress(tab, done, total) => self
                        .browser
                        .post(&json!({"event":"progress","tab":tab,"done":done,"total":total}))?,
                }
            }
            self.poll_bridge()?;
        }
        Ok(())
    }
}
pub fn start() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        ensure!(hr >= 0, "COM初期化エラー {hr:x}");
    }
    let _sta = Sta;
    let environment = Browser::begin()?;
    let hwnd = window()?;
    let (tx, rx) = mpsc::channel();
    let sender = Sender {
        tx,
        target: hwnd as usize,
    };
    EVENTS.with(|e| *e.borrow_mut() = Some(sender.clone()));
    // The native command line is known before WebView2 is created. Use the
    // same isolated document worker for startup and the eventual first tab.
    let startup = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("pdf")))
        .map(|file| service::Service::start(sender.clone(), Some(file)));
    let browser = Browser::new(
        windows::Win32::Foundation::HWND(hwnd),
        sender.clone(),
        environment,
    )?;
    CONTROLLER.with(|c| *c.borrow_mut() = Some(browser.controller.clone()));
    let mut host = Host {
        hwnd,
        browser,
        sender,
        sessions: HashMap::new(),
        bridge: None,
        #[cfg(feature = "ui-test")]
        bridge_test: None,
        startup,
        initialized: false,
    };
    unsafe {
        #[cfg(feature = "ui-test")]
        if std::env::var_os("PDF_EDITOR_TEST_CASE").is_some() {
            SetWindowPos(
                hwnd,
                null_mut(),
                -6400,
                -2800,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        #[cfg(not(feature = "ui-test"))]
        ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    let result = host.run(rx);
    CONTROLLER.with(|c| {
        c.borrow_mut().take();
    });
    drop(host);
    unsafe {
        DestroyWindow(hwnd);
    }
    result
}
