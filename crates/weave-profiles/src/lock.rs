//! Profile ownership shared by the desktop app, server and CLI.
//! The same file carries the human-readable record and the OS lock.
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, Local};
use serde::{Deserialize, Serialize};

use super::{LOCK, MANIFEST, ProfileError, ProfileStore, Result};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Process {
    Desktop,
    McpStdio,
    Cli,
    Server,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Holder {
    Run,
    Session,
    Debug,
    Edit,
    Login,
    Check,
    Inspect,
    Clean,
}

/// Supplied by the entry point, never taken from scenario or request JSON.
#[derive(Debug, Clone, Copy)]
pub struct LockContext {
    pub process: Process,
    pub client: &'static str,
}

impl Default for LockContext {
    fn default() -> Self {
        Self {
            process: Process::Cli,
            client: "CLI",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Owner {
    pid: u32,
    process: Process,
    holder: Holder,
    id: String,
    scenario: Option<String>,
    client: String,
    started_at: DateTime<FixedOffset>,
}

impl Owner {
    fn describe(&self) -> String {
        let kind = match self.holder {
            Holder::Run => "run",
            Holder::Session => "session",
            Holder::Debug => "debug session",
            Holder::Login => "manual sign-in",
            Holder::Clean => "manual cleanup",
            Holder::Inspect => "data inspection",
            Holder::Check => "sign-in check",
            Holder::Edit => "profile edit",
        };
        let scenario = self
            .scenario
            .as_ref()
            .map(|s| format!(" ({s})"))
            .unwrap_or_default();
        format!(
            "is used by {kind} {}{scenario}, started {} by {} (PID {})",
            self.id,
            self.started_at.with_timezone(&Local).format("%H:%M"),
            self.client,
            self.pid
        )
    }
}

enum Record {
    Current(Owner),
    Legacy(u32),
    Malformed,
}

impl Record {
    fn parse(bytes: &[u8]) -> Self {
        if let Ok(owner) = serde_json::from_slice::<Owner>(bytes)
            && owner.pid != 0
        {
            Self::Current(owner)
        } else if let Ok(pid) = serde_json::from_slice::<u32>(bytes)
            && pid != 0
        {
            Self::Legacy(pid)
        } else {
            Self::Malformed
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Current(owner) => owner.describe(),
            Self::Legacy(pid) => format!("is used by PID {pid} (legacy lock)"),
            Self::Malformed => "is locked while ownership is changing".into(),
        }
    }
}

#[derive(Debug)]
pub struct ProfileLock {
    path: PathBuf,
    file: File,
    record: Vec<u8>,
}

impl ProfileLock {
    pub(super) fn owns(&self, dir: &Path) -> bool {
        self.path == dir.join(LOCK)
    }
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        // Unlink before closing the handle. Never remove a replacement record.
        if same_file(&self.file, &self.path).unwrap_or(false)
            && fs::read(&self.path).is_ok_and(|bytes| bytes == self.record)
            && let Err(e) = fs::remove_file(&self.path)
        {
            tracing::warn!(path = %self.path.display(), "could not release profile lock: {e}");
        }
    }
}

impl ProfileStore {
    /// Convenience entry point for a standalone CLI run.
    pub fn lock(&self, profile: &str) -> Result<ProfileLock> {
        self.lock_for(
            profile,
            LockContext::default(),
            Holder::Run,
            &format!("cli-{}", std::process::id()),
            None,
        )
    }

    pub fn lock_for(
        &self,
        profile: &str,
        context: LockContext,
        holder: Holder,
        id: &str,
        scenario: Option<&str>,
    ) -> Result<ProfileLock> {
        let dir = self.dir(profile)?;
        if !dir.join(MANIFEST).is_file() {
            return Err(ProfileError::NotFound(profile.to_owned()));
        }
        let path = dir.join(LOCK);
        let busy = |message| ProfileError::Locked(profile.to_owned(), message);
        let (mut file, created) = match exclusive(&path) {
            Ok(pair) => pair,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                let record = fs::read(&path)
                    .map(|v| Record::parse(&v))
                    .unwrap_or(Record::Malformed);
                return Err(busy(record.describe()));
            }
            Err(e) => return Err(e.into()),
        };
        if !created {
            let record = Record::parse(&fs::read(&path)?);
            let pid = match &record {
                Record::Current(owner) => Some(owner.pid),
                Record::Legacy(pid) => Some(*pid),
                Record::Malformed => None,
            };
            if let Some(pid) = pid {
                match pid_alive(pid) {
                    Ok(true) => return Err(busy(record.describe())),
                    Err(e) => {
                        return Err(busy(format!(
                            "{}; could not verify PID: {e}",
                            record.describe()
                        )));
                    }
                    Ok(false) => tracing::warn!(profile, pid, "reclaiming stale profile lock"),
                }
            } else {
                tracing::warn!(profile, "replacing malformed profile lock");
            }
        }
        let owner = Owner {
            pid: std::process::id(),
            process: context.process,
            client: context.client.into(),
            holder,
            id: id.into(),
            scenario: scenario.map(str::to_owned),
            started_at: Local::now().fixed_offset(),
        };
        let record = serde_json::to_vec(&owner).expect("lock metadata serialises");
        // Rewrite the locked inode in place. Renaming a temporary file here
        // would allow a second process to lock a different inode.
        file.set_len(0)?;
        file.write_all(&record)?;
        Ok(ProfileLock { path, file, record })
    }
}

#[cfg(unix)]
fn same_file(file: &File, path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let held = file.metadata()?;
    let current = path.symlink_metadata()?;
    Ok(held.dev() == current.dev() && held.ino() == current.ino())
}

#[cfg(unix)]
fn exclusive(path: &Path) -> io::Result<(File, bool)> {
    use rustix::fs::{FlockOperation, OFlags, flock};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    loop {
        let (file, created) = match weave_schema::private_fs::create_new(path) {
            Ok(file) => (file, true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let file = match OpenOptions::new()
                    .write(true)
                    .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
                    .open(path)
                {
                    Ok(file) => file,
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                (file, false)
            }
            Err(e) => return Err(e),
        };
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        // A releasing owner may have unlinked this inode between open and flock.
        match same_file(&file, path) {
            Ok(false) => continue,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(true) => {}
        }
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(io::Error::other(
                "expected a regular, unshared profile lock file",
            ));
        }
        return Ok((file, created));
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> io::Result<bool> {
    use rustix::process::{Pid, test_kill_process};
    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("invalid process ID"))?;
    match test_kill_process(pid) {
        Ok(()) => Ok(true),
        Err(rustix::io::Errno::SRCH) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn exclusive(path: &Path) -> io::Result<(File, bool)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };

    // Permit readers to inspect the owner and Drop to unlink it. Deny every
    // other writer for the lifetime of this handle, including in our process.
    let mut options = OpenOptions::new();
    options
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let result = match options.create_new(true).open(path) {
        Ok(file) => Ok((file, true)),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            options.create_new(false).open(path).map(|f| (f, false))
        }
        Err(e) => Err(e),
    };
    let (file, created) = result.map_err(|e| {
        if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) {
            io::Error::from(ErrorKind::WouldBlock)
        } else {
            e
        }
    })?;
    if !file.metadata()?.is_file() || !same_file(&file, path)? {
        return Err(io::Error::other(
            "expected a regular, unshared profile lock file",
        ));
    }
    Ok((file, created))
}

#[cfg(windows)]
fn same_file(file: &File, path: &Path) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    fn identity(f: &File) -> io::Result<(u32, u32, u32, u32)> {
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: the file stays open and the API initializes info on success.
        let info = unsafe {
            if GetFileInformationByHandle(f.as_raw_handle(), info.as_mut_ptr()) == 0 {
                return Err(io::Error::last_os_error());
            }
            info.assume_init()
        };
        Ok((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            info.nNumberOfLinks,
        ))
    }
    let held = identity(file)?;
    Ok(held.3 == 1 && held == identity(&File::open(path)?)?)
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is local, queried only when valid and closed once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            let err = io::Error::last_os_error();
            return if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                Ok(false)
            } else {
                Err(err)
            };
        }
        let mut code = 0;
        let result = if GetExitCodeProcess(handle, &mut code) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(code == STILL_ACTIVE as u32)
        };
        CloseHandle(handle);
        result
    }
}
