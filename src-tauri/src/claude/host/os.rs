//! The local channel to the terminal host: a Unix socket in a folder only the user can enter, or a Windows
//! named pipe whose access list names only the user. Whoever gets through it can run programs as the user,
//! so both ends also check the other one: the user id here (Unix), the token in `mod.rs` (everywhere).
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}
pub type Stream = Box<dyn Io>;

#[cfg(unix)]
mod sys {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use tokio::net::{UnixListener, UnixStream};

    pub fn elevated() -> bool {
        false
    }

    fn me() -> u32 {
        // SAFETY: a plain system call.
        unsafe { libc::geteuid() }
    }

    /// Only the user themselves: not another user, and not root either (root needs no socket).
    pub fn allowed(peer: u32, me: u32) -> bool {
        peer == me
    }

    fn checked(s: UnixStream) -> io::Result<UnixStream> {
        match s.peer_cred() {
            Ok(c) if allowed(c.uid(), me()) => Ok(s),
            _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, "the other end belongs to another user")),
        }
    }

    /// `dir` exists, is the user's own and nobody else may enter it.
    pub fn private_dir(dir: &Path) -> io::Result<()> {
        match std::fs::DirBuilder::new().mode(0o700).recursive(true).create(dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let m = std::fs::symlink_metadata(dir)?;
        if !m.is_dir() || m.uid() != me() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is not a folder of this user", dir.display())));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }

    /// A new endpoint. A socket's path has a length limit (104 bytes on macOS): in `/tmp/devcat-<uid>` then.
    pub fn new_endpoint(dir: &Path) -> io::Result<String> {
        let name = format!("{}.sock", hex::encode(crate::remote::store::random_bytes::<8>()));
        let p = dir.join(&name);
        let p = if p.as_os_str().len() < 100 {
            p
        } else {
            let short = PathBuf::from(format!("/tmp/devcat-{}", me()));
            private_dir(&short)?;
            short.join(name)
        };
        p.into_os_string().into_string().map_err(|_| io::Error::other("the data folder's name is not UTF-8"))
    }

    /// What a host that was killed left behind.
    pub fn remove_endpoint(ep: &str) {
        if ep.ends_with(".sock") {
            let _ = std::fs::remove_file(ep);
        }
    }

    pub struct Listener(UnixListener);

    impl Listener {
        /// (before the host starts anything: the umask is the whole process's)
        pub fn bind(ep: &str) -> io::Result<Listener> {
            // SAFETY: plain system calls; the old mask is put back.
            let old = unsafe { libc::umask(0o077) };
            let bound = UnixListener::bind(ep);
            unsafe { libc::umask(old) };
            let l = bound?;
            std::fs::set_permissions(ep, std::fs::Permissions::from_mode(0o600))?;
            Ok(Listener(l))
        }

        /// The next connection of this user; others are dropped.
        pub async fn accept(&mut self) -> io::Result<Stream> {
            loop {
                let (s, _) = self.0.accept().await?;
                if let Ok(s) = checked(s) {
                    return Ok(Box::new(s));
                }
            }
        }
    }

    pub async fn connect(ep: &str) -> io::Result<Stream> {
        Ok(Box::new(checked(UnixStream::connect(ep).await?)?))
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::ffi::c_void;
    use std::path::Path;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::{HSTRING, PWSTR};

    /// (in the user's profile, whose access list the folder inherits)
    pub fn private_dir(dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }

    pub fn new_endpoint(_: &Path) -> io::Result<String> {
        Ok(format!(r"\\.\pipe\devcat-terminals-{}", hex::encode(crate::remote::store::random_bytes::<16>())))
    }

    /// (a pipe goes with its process)
    pub fn remove_endpoint(_: &str) {}

    /// Does this process run as administrator? (yes, when Windows doesn't say)
    pub fn elevated() -> bool {
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 1 };
        let mut len = 0u32;
        // SAFETY: the token handle is ours until it's closed; `e` is what TokenElevation fills, with its size.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_ok() {
                let _ = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut len);
                let _ = CloseHandle(token);
            }
        }
        e.TokenIsElevated != 0
    }

    /// The security identifier of the user this process runs as ("S-1-5-21-…").
    fn my_sid() -> io::Result<String> {
        // SAFETY: the token handle is ours until it's closed; the buffer has the size the system asked for and
        // is aligned for TOKEN_USER; the string is the system's until LocalFree.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            let got = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len);
            let _ = CloseHandle(token);
            got?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text)?;
            let sid = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            sid.map_err(io::Error::other)
        }
    }

    pub struct Listener {
        ep: String,
        next: NamedPipeServer,
    }

    /// One instance of the pipe. Its access list is "this user, nobody else", nothing inherited.
    fn instance(ep: &str, first: bool) -> io::Result<NamedPipeServer> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", my_sid()?));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sd` is the system's until LocalFree, after the pipe (which copies it) exists; `sa` lives
        // across the call.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None)?;
            let mut sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let made = ServerOptions::new()
                // (someone else's pipe of that name: refused)
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(ep, (&raw mut sa).cast::<c_void>());
            LocalFree(Some(HLOCAL(sd.0)));
            made
        }
    }

    impl Listener {
        pub fn bind(ep: &str) -> io::Result<Listener> {
            Ok(Listener { ep: ep.to_string(), next: instance(ep, true)? })
        }

        pub async fn accept(&mut self) -> io::Result<Stream> {
            self.next.connect().await?;
            let after = instance(&self.ep, false)?;
            Ok(Box::new(std::mem::replace(&mut self.next, after)))
        }
    }

    pub async fn connect(ep: &str) -> io::Result<Stream> {
        const PIPE_BUSY: i32 = 231;
        let mut tries = 0;
        loop {
            // (tokio lets the server identify this user, not act as them)
            match ClientOptions::new().open(ep) {
                Ok(c) => return Ok(Box::new(c)),
                Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && tries < 50 => tries += 1,
                Err(e) => return Err(e),
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

#[cfg(all(test, unix))]
pub use sys::allowed;
pub use sys::{Listener, connect, elevated, new_endpoint, private_dir, remove_endpoint};
