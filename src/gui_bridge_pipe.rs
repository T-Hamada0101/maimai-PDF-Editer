//! One local pipe per opt-in grant. No discovery, files or inherited handles.
//! Exactly one authenticated request per connection. Both directions have
//! bounded frames and deadlines, including peers which never finish a write.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    io,
    mem::{size_of, size_of_val},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Cryptography::*, *},
    Storage::FileSystem::*,
    System::{IO::*, Pipes::*, Threading::*},
};

const MAX_REQUEST: usize = 8 * 1024 * 1024;
const MAX_REPLY: usize = 16 * 1024 * 1024;
// FILE_GENERIC_WRITE includes FILE_APPEND_DATA, the same bit as
// FILE_CREATE_PIPE_INSTANCE. A client only needs this existing endpoint.
const CLIENT_ACCESS: FILE_ACCESS_RIGHTS =
    FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
const IO: Duration = Duration::from_secs(5);
pub(super) const COMMAND: Duration = Duration::from_secs(120);
const OFFLINE: &str = "AI 連携に接続できません。許可と接続コードを確認してください。";

fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // All callers pass freshly created, non-inheritable kernel handles.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// The name contains only the random endpoint. The 192-bit bearer token
// and expected server PID are never filenames, command-line args, or logs.
pub(super) struct Endpoint([u8; 40]);

impl Endpoint {
    fn new() -> Result<Self> {
        let mut data = [0; 40];
        let status = unsafe {
            BCryptGenRandom(
                null_mut(),
                data.as_mut_ptr(),
                40,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        ensure!(status >= 0, "接続コードを生成できません。");
        data[..4].copy_from_slice(&std::process::id().to_le_bytes());
        Ok(Self(data))
    }

    pub(super) fn parse(code: &str) -> Result<Self> {
        let code = code.trim().strip_prefix("M1-").context(OFFLINE)?;
        ensure!(code.len() == 54, "{OFFLINE}");
        let data: [u8; 40] = URL_SAFE_NO_PAD
            .decode(code)
            .ok()
            .and_then(|v| v.try_into().ok())
            .context(OFFLINE)?;
        Ok(Self(data))
    }

    fn code(&self) -> String {
        format!("M1-{}", URL_SAFE_NO_PAD.encode(self.0))
    }

    fn name(&self) -> Vec<u16> {
        format!(
            r"\\.\pipe\PdfEditor-MCP-{}",
            URL_SAFE_NO_PAD.encode(&self.0[4..16])
        )
        .encode_utf16()
        .chain([0])
        .collect()
    }

    fn open(&self) -> Result<OwnedHandle> {
        let name = self.name();
        let until = Instant::now() + IO;
        loop {
            let opened = unsafe {
                own(CreateFileW(
                    name.as_ptr(),
                    CLIENT_ACCESS,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                ))
            };
            match opened {
                Ok(handle) => {
                    let mut pid = 0;
                    unsafe {
                        check(GetNamedPipeServerProcessId(
                            handle.as_raw_handle(),
                            &mut pid,
                        ))?
                    };
                    ensure!(pid.to_le_bytes() == self.0[..4], "{OFFLINE}");
                    return Ok(handle);
                }
                Err(err)
                    if err.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                        && Instant::now() < until =>
                {
                    unsafe { WaitNamedPipeW(name.as_ptr(), 100) };
                }
                Err(_) => bail!("{OFFLINE}"),
            }
        }
    }

    pub(super) fn request(&self, input: &[u8]) -> Result<Value> {
        ensure!(input.len() <= MAX_REQUEST, "要求が大きすぎます。");
        let handle = self.open()?;
        let pipe = Pipe {
            handle: handle.as_raw_handle(),
            stop: None,
        };
        let until = Instant::now() + IO;
        pipe.write(&self.0[16..], until)?;
        pipe.send(input, until)?;
        let bytes = pipe.receive(MAX_REPLY, until + COMMAND).context(OFFLINE)?;
        // ACK before the server disconnects and discards unread bytes.
        let _ = pipe.write(&[1], Instant::now() + IO);
        let mut response: Value = serde_json::from_slice(&bytes)?;
        if let Some(msg) = response["error"].as_str() {
            bail!("{msg}")
        }
        Ok(response["value"].take())
    }
}

// Restrict the DACL to this process's user SID. The default pipe DACL
// would also allow other local users to read. Restrict to this login
// session separately and reject remote clients in the kernel.
fn listener(endpoint: &Endpoint) -> Result<(OwnedHandle, u32)> {
    let mut raw = null_mut();
    let mut session = 0u32;
    unsafe {
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw))?;
        let token = own(raw)?;
        let mut bytes = 0;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&raw mut session).cast(),
            4,
            &mut bytes,
        ))?;
        // Aligned storage for TOKEN_USER + a variable SID, and ACL + one ACE.
        let mut user = [0usize; 32];
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut bytes,
        ))?;
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut storage = [0u32; 32];
        let acl = storage.as_mut_ptr().cast();
        check(InitializeAcl(
            acl,
            size_of_val(&storage) as u32,
            ACL_REVISION,
        ))?;
        check(AddAccessAllowedAce(acl, ACL_REVISION, CLIENT_ACCESS, sid))?;
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let sd = (&raw mut descriptor).cast();
        check(InitializeSecurityDescriptor(sd, 1))?;
        check(SetSecurityDescriptorDacl(sd, 1, acl, 0))?;
        let attr = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let pipe = own(CreateNamedPipeW(
            endpoint.name().as_ptr(),
            FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED | PIPE_ACCESS_DUPLEX,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            1000,
            &attr,
        ))?;
        Ok((pipe, session))
    }
}

struct Pipe {
    handle: HANDLE,
    stop: Option<HANDLE>,
}

impl Pipe {
    // The caller owns the buffers for the entire operation, including the
    // completion of a cancelled request. No borrowed data escapes this call.
    fn run(&self, until: Instant, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<usize> {
        let timeout = until.saturating_duration_since(Instant::now()).as_millis() as u32;
        if timeout == 0
            || self
                .stop
                .is_some_and(|stop| unsafe { WaitForSingleObject(stop, 0) } != WAIT_TIMEOUT)
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        unsafe {
            let event = own(CreateEventW(null(), 1, 0, null()))?;
            let mut state = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..Default::default()
            };
            let mut count = 0;
            if start(&raw mut state) == 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                    return Err(err);
                }
                let events = [state.hEvent, self.stop.unwrap_or(null_mut())];
                let n = if self.stop.is_some() { 2 } else { 1 };
                if WaitForMultipleObjects(n, events.as_ptr(), 0, timeout) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &state);
                    GetOverlappedResult(self.handle, &state, &mut count, 1);
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
            check(GetOverlappedResult(self.handle, &state, &mut count, 1))?;
            Ok(count as usize)
        }
    }

    fn write(&self, data: &[u8], until: Instant) -> Result<()> {
        let n = self.run(until, |state| unsafe {
            WriteFile(
                self.handle,
                data.as_ptr(),
                data.len() as u32,
                null_mut(),
                state,
            )
        })?;
        ensure!(n == data.len(), "{OFFLINE}");
        Ok(())
    }

    fn read(&self, mut data: &mut [u8], until: Instant) -> Result<()> {
        while !data.is_empty() {
            let n = self.run(until, |state| unsafe {
                ReadFile(
                    self.handle,
                    data.as_mut_ptr(),
                    data.len() as u32,
                    null_mut(),
                    state,
                )
            })?;
            ensure!(n != 0, "{OFFLINE}");
            data = &mut data[n..];
        }
        Ok(())
    }

    fn send(&self, data: &[u8], until: Instant) -> Result<()> {
        self.write(&(data.len() as u32).to_le_bytes(), until)?;
        self.write(data, until)
    }

    fn receive(&self, max: usize, until: Instant) -> Result<Vec<u8>> {
        let mut header = [0; 4];
        self.read(&mut header, until)?;
        let size = u32::from_le_bytes(header) as usize;
        ensure!(
            (1..=max).contains(&size),
            "AI 連携のデータサイズが不正です。"
        );
        let mut input = vec![0; size];
        self.read(&mut input, until)?;
        Ok(input)
    }

    fn serve(
        &self,
        endpoint: &Endpoint,
        session: u32,
        expires: Instant,
        call: &impl Fn(&[u8]) -> Result<Value>,
    ) -> Result<()> {
        let mut peer = 0;
        unsafe { check(GetNamedPipeClientSessionId(self.handle, &mut peer))? };
        ensure!(peer == session, "{OFFLINE}");
        let until = expires.min(Instant::now() + IO);
        let mut proof = [0; 24];
        self.read(&mut proof, until)?;
        ensure!(proof == endpoint.0[16..], "{OFFLINE}");
        let message = self.receive(MAX_REQUEST, until)?;
        let mut bytes = match call(&message) {
            Ok(data) => serde_json::to_vec(&json!({"value":data}))?,
            Err(err) => serde_json::to_vec(&json!({"error":err.to_string()}))?,
        };
        if bytes.len() > MAX_REPLY {
            bytes =
                serde_json::to_vec(&json!({"error":"応答が大きすぎます。範囲を絞ってください。"}))?;
        }
        let until = expires.min(Instant::now() + IO);
        self.send(&bytes, until)?;
        self.read(&mut [0], until)
    }
}

pub(super) struct Guard(Arc<OwnedHandle>);

impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }
}

pub(super) fn listen(
    expires: Instant,
    call: impl Fn(&[u8]) -> Result<Value> + Send + 'static,
) -> Result<(Guard, String)> {
    let endpoint = Endpoint::new()?;
    let code = endpoint.code();
    let (handle, session) = listener(&endpoint)?;
    let stop = Arc::new(unsafe { own(CreateEventW(null(), 1, 0, null()))? });
    let guard = Guard(stop.clone());
    std::thread::Builder::new()
        .name("gui-mcp".into())
        .spawn(move || {
            let pipe = Pipe {
                handle: handle.as_raw_handle(),
                stop: Some(stop.as_raw_handle()),
            };
            while Instant::now() < expires
                && unsafe { WaitForSingleObject(stop.as_raw_handle(), 0) } == WAIT_TIMEOUT
            {
                let result = pipe.run(expires, |state| unsafe {
                    ConnectNamedPipe(pipe.handle, state)
                });
                match result {
                    Ok(_) => {}
                    Err(err) if err.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => {}
                    Err(err) if err.raw_os_error() == Some(ERROR_NO_DATA as i32) => {
                        unsafe { DisconnectNamedPipe(pipe.handle) };
                        continue;
                    }
                    Err(_) => break,
                }
                let _ = pipe.serve(&endpoint, session, expires, &call);
                unsafe { DisconnectNamedPipe(pipe.handle) };
            }
        })?;
    Ok((guard, code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        mem::offset_of,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn pipe_dacl_grants_only_client_io() -> Result<()> {
        let endpoint = Endpoint::new()?;
        let (pipe, _) = listener(&endpoint)?;
        // GetKernelObjectSecurity returns a self-relative descriptor. Keep all
        // offsets inside its returned byte count, without dereferencing ACL or
        // ACE pointers supplied through out parameters.
        #[repr(align(4))]
        struct Descriptor([u8; 1024]);
        let mut descriptor = Descriptor([0; 1024]);
        let mut needed = 0;
        // SAFETY: The pipe is live and the writable buffer is DWORD-aligned.
        let len = unsafe {
            check(GetKernelObjectSecurity(
                pipe.as_raw_handle(),
                DACL_SECURITY_INFORMATION,
                descriptor.0.as_mut_ptr().cast(),
                descriptor.0.len() as u32,
                &mut needed,
            ))?;
            // Windows may leave needed at zero when the buffer was sufficient.
            GetSecurityDescriptorLength(descriptor.0.as_mut_ptr().cast()) as usize
        };
        assert!(len >= size_of::<SECURITY_DESCRIPTOR_RELATIVE>());
        let sd = &descriptor.0[..len];
        fn word(data: &[u8], offset: usize) -> u16 {
            u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
        }
        fn dword(data: &[u8], offset: usize) -> u32 {
            u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
        }
        let control = word(sd, offset_of!(SECURITY_DESCRIPTOR_RELATIVE, Control));
        let flags = SE_SELF_RELATIVE | SE_DACL_PRESENT;
        assert_eq!(control & flags, flags);
        let start = dword(sd, offset_of!(SECURITY_DESCRIPTOR_RELATIVE, Dacl)) as usize;
        assert!(start >= size_of::<SECURITY_DESCRIPTOR_RELATIVE>());
        let acl = &sd[start..];
        let acl = &acl[..word(acl, offset_of!(ACL, AclSize)) as usize];
        assert_eq!(word(acl, offset_of!(ACL, AceCount)), 1);
        let ace = &acl[size_of::<ACL>()..];
        let ace = &ace[..word(ace, offset_of!(ACE_HEADER, AceSize)) as usize];
        assert_eq!(ace[offset_of!(ACE_HEADER, AceType)], 0); // ACCESS_ALLOWED_ACE_TYPE
        let mask = dword(ace, offset_of!(ACCESS_ALLOWED_ACE, Mask));
        assert_eq!(mask, CLIENT_ACCESS);
        assert_eq!(mask & FILE_CREATE_PIPE_INSTANCE, 0);
        Ok(())
    }

    #[test]
    fn local_only_bounded_authenticated_and_revocable() -> Result<()> {
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let (guard, code) = listen(Instant::now() + Duration::from_secs(30), move |bytes| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(json!({"bytes":bytes.len(),"frame":"x".repeat(160000)}))
        })?;
        assert!(Endpoint::parse(r"\\host\pipe\other").is_err());
        assert!(Endpoint::parse(&format!("{code}/extra")).is_err());
        let endpoint = Endpoint::parse(&code)?;
        let excess = unsafe {
            own(CreateFileW(
                endpoint.name().as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            ))
        };
        assert_eq!(
            excess.err().and_then(|e| e.raw_os_error()),
            Some(ERROR_ACCESS_DENIED as i32)
        );
        let mut fake = Endpoint::parse(&code)?;
        fake.0[0] ^= 1;
        assert!(fake.request(b"{}").is_err()); // mismatched server PID
        fake.0[0] ^= 1;
        fake.0[39] ^= 1;
        assert!(fake.request(b"{}").is_err()); // correct endpoint, bad secret
        assert!(endpoint.request(&vec![0; MAX_REQUEST + 1]).is_err());
        assert_eq!(count.load(Ordering::Relaxed), 0);
        for n in [1, 200000, 70000] {
            let result = endpoint.request(&vec![0; n])?;
            assert_eq!(result["bytes"], n);
            assert_eq!(result["frame"].as_str().unwrap().len(), 160000);
        }
        assert_eq!(count.load(Ordering::Relaxed), 3);
        let idle = endpoint.open()?; // revoke with an unauthenticated peer stalled
        drop(guard);
        let mut byte = 0;
        let pipe = Pipe {
            handle: idle.as_raw_handle(),
            stop: None,
        };
        assert!(
            pipe.read(std::slice::from_mut(&mut byte), Instant::now() + IO)
                .is_err()
        );
        drop(idle);
        assert!(endpoint.request(b"{}").is_err());
        Ok(())
    }
}
