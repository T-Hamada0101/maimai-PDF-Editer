//! One executable, two roles. A job owns an AppContainer with no network
//! capabilities. Only two anonymous pipes cross the boundary. The worker is
//! given PDF bytes and typed local operations, never a source or output path.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Isolation::DeriveAppContainerSidFromAppContainerName, *},
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
fn check(v: i32) -> io::Result<()> {
    if v == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn own(h: HANDLE) -> io::Result<OwnedHandle> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: only called for new native handles, each exactly once.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}
fn pipe(read_in_worker: bool) -> io::Result<(File, File)> {
    let mut r = null_mut();
    let mut w = null_mut();
    let attr = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: 1,
        lpSecurityDescriptor: null_mut(),
    };
    unsafe {
        check(CreatePipe(&mut r, &mut w, &attr, 0))?;
    }
    let pair = (File::from(own(r)?), File::from(own(w)?));
    unsafe {
        check(SetHandleInformation(
            if read_in_worker { w } else { r },
            HANDLE_FLAG_INHERIT,
            0,
        ))?;
    }
    Ok(pair)
}
struct Sid(PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        unsafe {
            FreeSid(self.0);
        }
    }
}
struct StartupList(Vec<usize>);
impl StartupList {
    fn ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_ptr().cast_mut().cast()
    }
    fn new() -> io::Result<Self> {
        let mut len = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut len);
        }
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut bytes = vec![0usize; len.div_ceil(size_of::<usize>())];
        unsafe {
            check(InitializeProcThreadAttributeList(
                bytes.as_mut_ptr().cast(),
                2,
                0,
                &mut len,
            ))?;
        }
        Ok(Self(bytes))
    }
    fn set<T>(&mut self, key: u32, data: &T) -> io::Result<()> {
        unsafe {
            check(UpdateProcThreadAttribute(
                self.ptr(),
                0,
                key as usize,
                (data as *const T).cast(),
                size_of_val(data),
                null_mut(),
                null(),
            ))
        }
    }
}
impl Drop for StartupList {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.ptr());
        }
    }
}

pub fn isolated() -> bool {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let Ok(_token) = own(token) else { return false };
    let mut yes = 0u32;
    let mut len = 0;
    unsafe {
        GetTokenInformation(
            token,
            TokenIsAppContainer,
            (&mut yes as *mut u32).cast(),
            4,
            &mut len,
        ) != 0
            && yes == 1
    }
}

#[derive(Clone, Copy)]
enum WorkerRole {
    Document,
    Reader,
    Inspector,
}

fn container_sid(role: WorkerRole) -> Result<Sid> {
    let mut raw_sid = null_mut();
    let name = wide(OsStr::new(crate::config::RENDER_PROFILE));
    // An inspector can be the first worker ever started for this user.
    // Only ordinary readers always have an initialized document worker.
    // Concurrent CreateAppContainerProfile calls for the same profile can
    // fail. Resolve that same profile's SID separately for each reader.
    if !matches!(role, WorkerRole::Reader) {
        let hr = unsafe {
            Isolation::CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut raw_sid,
            )
        };
        if hr >= 0 && !raw_sid.is_null() {
            return Ok(Sid(raw_sid));
        }
        ensure!(
            hr as u32 == 0x800700b7,
            "AppContainer profile unavailable ({hr:X})"
        );
    }
    let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut raw_sid) };
    ensure!(
        hr >= 0 && !raw_sid.is_null(),
        "AppContainer SID unavailable ({hr:X})"
    );
    Ok(Sid(raw_sid))
}

fn start(role: WorkerRole) -> Result<(OwnedHandle, File, File)> {
    let me = std::env::current_exe()?;
    let exe = wide(me.as_os_str());
    let mut args = wide(OsStr::new(&format!(r#""{}" --pdf-worker"#, me.display())));
    let root = std::env::var("SystemRoot")?;
    let cwd = wide(OsStr::new(&root));
    // Windows rewrites the profile and temporary paths for AppContainer.
    // Its process creation API needs the original known-folder entries.
    let mut env: Vec<u16> = Vec::new();
    for name in [
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "ProgramFiles",
        "SystemDrive",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "WINDIR",
    ] {
        if let Some(val) = std::env::var_os(name) {
            env.extend(format!("{name}=").encode_utf16());
            env.extend(wide(&val));
        }
    }
    env.push(0);
    let (input, to_child) = pipe(true)?;
    let (from_child, output) = pipe(false)?;
    let job = own(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = match role {
        WorkerRole::Document => 3 * 1024 * 1024 * 1024,
        WorkerRole::Reader | WorkerRole::Inspector => 512 * 1024 * 1024,
    };
    unsafe {
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ))?;
    }
    let sid = container_sid(role)?;
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        Capabilities: null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    let handles = [input.as_raw_handle(), output.as_raw_handle()];
    let mut attrs = StartupList::new()?;
    attrs.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    attrs.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &security)?;
    let si = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: handles[0],
            hStdOutput: handles[1],
            hStdError: handles[1],
            ..Default::default()
        },
        lpAttributeList: attrs.ptr(),
    };
    let mut info = PROCESS_INFORMATION::default();
    // All referenced buffers stay live until CreateProcessW has returned.
    // A suspended child cannot run before the job and memory cap are in force.
    unsafe {
        check(CreateProcessW(
            exe.as_ptr(),
            args.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_SUSPENDED
                | CREATE_NO_WINDOW,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &si.StartupInfo,
            &mut info,
        ))
        .context("PDF専用プロセスを起動できません。")?;
    }
    let proc = own(info.hProcess)?;
    let thread = own(info.hThread)?;
    unsafe {
        if let Err(e) = check(AssignProcessToJobObject(
            job.as_raw_handle(),
            proc.as_raw_handle(),
        )) {
            TerminateProcess(proc.as_raw_handle(), 1);
            return Err(e.into());
        }
        ensure!(
            ResumeThread(thread.as_raw_handle()) != u32::MAX,
            "PDF専用プロセスを開始できません。"
        );
    }
    Ok((job, to_child, from_child))
}

const MAX_BODY: usize = 512 * 1024 * 1024;
const MAX_JSON: usize = 64 * 1024 * 1024;
fn send(w: &mut impl Write, header: &Value, data: &[u8]) -> Result<()> {
    let bytes = serde_json::to_vec(header)?;
    ensure!(
        bytes.len() <= MAX_JSON && data.len() <= MAX_BODY,
        "処理の上限を超えました。範囲を分けてください。"
    );
    w.write_all(&(bytes.len() as u32).to_le_bytes())?;
    w.write_all(&(data.len() as u32).to_le_bytes())?;
    w.write_all(&bytes)?;
    w.write_all(data)?;
    w.flush()?;
    Ok(())
}
fn recv(r: &mut impl Read) -> Result<(Value, Vec<u8>)> {
    let mut len = [0; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    r.read_exact(&mut len)?;
    let m = u32::from_le_bytes(len) as usize;
    ensure!(
        n <= MAX_JSON && m <= MAX_BODY,
        "処理データのサイズが不正です。"
    );
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes)?;
    let header = serde_json::from_slice(&bytes)?;
    let mut data = vec![0; m];
    r.read_exact(&mut data)?;
    Ok((header, data))
}

pub fn serve() -> Result<()> {
    ensure!(
        isolated(),
        "PDF処理はアプリ専用の隔離環境でのみ実行できます。"
    );
    let mut r = io::stdin().lock();
    let mut w = io::stdout().lock();
    let mut engine = crate::engine::Engine::default();
    send(&mut w, &json!({"isolated":true}), &[])?;
    while let Ok((request, blob)) = recv(&mut r) {
        match engine.apply(request, blob) {
            Ok((info, data)) => send(&mut w, &json!({"result":info}), &data)?,
            Err(e) => send(&mut w, &json!({"error":format!("{e:#}")}), &[])?,
        }
    }
    Ok(())
}

pub struct Worker {
    _job: Arc<OwnedHandle>,
    timer: mpsc::Sender<bool>,
    tx: File,
    rx: File,
}
impl Worker {
    pub fn new() -> Result<Self> {
        Self::launch(WorkerRole::Document)
    }
    pub fn reader() -> Result<Self> {
        // A slow helper can be dropped and its page retried on the main worker.
        Self::launch(WorkerRole::Reader)
    }
    pub fn inspector() -> Result<Self> {
        Self::launch(WorkerRole::Inspector)
    }
    fn launch(role: WorkerRole) -> Result<Self> {
        let (job, tx, rx) = start(role)?;
        let timeout = Duration::from_secs(match role {
            WorkerRole::Document => 300,
            WorkerRole::Reader | WorkerRole::Inspector => 5,
        });
        let job = Arc::new(job);
        let (timer, events) = mpsc::channel::<bool>();
        let weak = Arc::downgrade(&job);
        thread::Builder::new()
            .name("pdf-watchdog".into())
            .spawn(move || {
                while let Ok(armed) = events.recv() {
                    if armed && events.recv_timeout(timeout) == Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        if let Some(active) = weak.upgrade() {
                            unsafe {
                                TerminateJobObject(active.as_raw_handle(), 2);
                            }
                        }
                        break;
                    }
                }
            })?;
        let mut worker = Self {
            _job: job,
            timer,
            tx,
            rx,
        };
        worker.timer.send(true)?;
        let (hello, _) = recv(&mut worker.rx).context("PDF処理の起動を確認できません。")?;
        worker.timer.send(false)?;
        ensure!(hello["isolated"] == true, "PDF処理の隔離を確認できません。");
        Ok(worker)
    }
    pub fn request(&mut self, query: Value, blob: &[u8]) -> Result<(Value, Vec<u8>)> {
        self.timer.send(true)?;
        let received = send(&mut self.tx, &query, blob).and_then(|()| recv(&mut self.rx));
        let _ = self.timer.send(false);
        let (mut header, data) =
            received.context("PDF処理が中断されました。原本から開き直してください。")?;
        if let Some(text) = header["error"].as_str() {
            anyhow::bail!("{text}")
        }
        Ok((header["result"].take(), data))
    }
}
