//! Child-process hygiene shared by the adapters.
//!
//! - `spawn_managed`: starts a child with `kill_on_drop`, no console window and,
//!   on Windows, inside a Job Object with `KILL_ON_JOB_CLOSE`, so the child dies
//!   with ORION even if ORION crashes.
//! - `IdleTimer`: one timer per adapter (no polling) that fires a callback after
//!   5 minutes without activity, and stays paused while a request is running.
//! - small helpers: `find_executable`, `open_in_browser`, `iso_utc`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::Instant;

/// Idle time after which an adapter stops its child process.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------------------------------------------------------------- Job Object

#[cfg(windows)]
mod job {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows::core::PCWSTR;

    /// Owns a Job Object handle. Closing it kills every process in the job.
    pub struct Job(HANDLE);

    // SAFETY: a Job Object handle can be used and closed from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn create_and_assign(process: *mut c_void) -> windows::core::Result<Self> {
            // SAFETY: plain Win32 calls with valid arguments; the handle is closed
            // in `Drop` (or right here on error).
            unsafe {
                let handle = CreateJobObjectW(None, PCWSTR::null())?;
                let job = Self(handle);
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    std::ptr::addr_of!(info).cast::<c_void>(),
                    u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                        .unwrap_or(0),
                )?;
                AssignProcessToJobObject(job.0, HANDLE(process))?;
                Ok(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is valid and owned by us.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

// ------------------------------------------------------------- ManagedChild

/// A child process that cannot outlive ORION.
pub struct ManagedChild {
    child: Child,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

impl ManagedChild {
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// True when the process was placed in a kill-on-close Job Object.
    #[must_use]
    pub fn in_job(&self) -> bool {
        #[cfg(windows)]
        {
            self._job.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Waits for the process to exit.
    ///
    /// # Errors
    /// Returns the OS error if waiting fails.
    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait().await
    }

    /// Kills the process and waits for it. Safe to call twice.
    pub async fn kill(&mut self) {
        let _ = self.child.kill().await;
    }
}

/// Starts `cmd` as a managed child: stdio piped, no console window,
/// `kill_on_drop`, inside a Job Object with kill-on-close (Windows).
///
/// # Errors
/// Returns the OS error if the process cannot be started.
pub fn spawn_managed(mut cmd: Command) -> std::io::Result<ManagedChild> {
    cmd.kill_on_drop(true);
    cmd.stdin(std::process::Stdio::piped());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let child = cmd.spawn()?;
    #[cfg(windows)]
    {
        // If the job cannot be created the process still dies on drop
        // (`kill_on_drop`); we only lose the "ORION crashed" protection.
        let job = child
            .raw_handle()
            .and_then(|h| job::Job::create_and_assign(h).ok());
        Ok(ManagedChild { child, _job: job })
    }
    #[cfg(not(windows))]
    {
        Ok(ManagedChild { child })
    }
}

// ---------------------------------------------------------------- IdleTimer

type IdleCallback = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// One timer, no polling: a single task sleeps until the current deadline and
/// wakes only when the deadline changes (`touch`, `hold`) or expires.
pub struct IdleTimer {
    timeout: Duration,
    tx: watch::Sender<Option<Instant>>,
}

impl IdleTimer {
    /// `on_idle` runs once each time the process has been idle for `timeout`.
    /// The timer task ends when the `IdleTimer` is dropped.
    pub fn new<F, Fut>(timeout: Duration, on_idle: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let callback: IdleCallback =
            Arc::new(move || -> BoxFuture<'static, ()> { Box::pin(on_idle()) });
        let (tx, mut rx) = watch::channel::<Option<Instant>>(None);
        tokio::spawn(async move {
            loop {
                let deadline = *rx.borrow_and_update();
                match deadline {
                    None => {
                        if rx.changed().await.is_err() {
                            return;
                        }
                    }
                    Some(at) => {
                        tokio::select! {
                            () = tokio::time::sleep_until(at) => {
                                callback().await;
                                // The expired deadline stays in the channel: wait for
                                // a new one (touch/hold) instead of firing again.
                                if !rx.has_changed().unwrap_or(false) && rx.changed().await.is_err() {
                                    return;
                                }
                            }
                            changed = rx.changed() => {
                                if changed.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        });
        Self { timeout, tx }
    }

    /// Records activity: the process will be stopped `timeout` from now.
    pub fn touch(&self) {
        self.tx.send_replace(Some(Instant::now() + self.timeout));
    }

    /// Pauses the timer while a request is running; re-arms on drop.
    #[must_use]
    pub fn hold(&self) -> IdleHold<'_> {
        self.tx.send_replace(None);
        IdleHold { timer: self }
    }

    /// Disarms the timer (the process was stopped by other means).
    pub fn disarm(&self) {
        self.tx.send_replace(None);
    }
}

pub struct IdleHold<'a> {
    timer: &'a IdleTimer,
}

impl Drop for IdleHold<'_> {
    fn drop(&mut self) {
        self.timer.touch();
    }
}

/// Result of a short command run with `run_capture`.
#[derive(Debug)]
pub struct Captured {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a short command to completion (managed child, no window), capturing at
/// most 64 KiB of each stream. Returns `None` on timeout or spawn failure.
pub async fn run_capture(cmd: Command, timeout: Duration) -> Option<Captured> {
    use tokio::io::AsyncReadExt;
    async fn read_capped<R: tokio::io::AsyncRead + Unpin>(r: Option<R>) -> String {
        let mut buf = Vec::new();
        if let Some(r) = r {
            let _ = r.take(65_536).read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    }
    let mut child = spawn_managed(cmd).ok()?;
    drop(child.take_stdin());
    let out = child.take_stdout();
    let err = child.take_stderr();
    let run = async {
        let (stdout, stderr) = tokio::join!(read_capped(out), read_capped(err));
        let status = child.wait().await.ok()?;
        Some(Captured {
            success: status.success(),
            code: status.code(),
            stdout,
            stderr,
        })
    };
    let result = tokio::time::timeout(timeout, run).await.ok().flatten();
    if result.is_none() {
        child.kill().await;
    }
    result
}

// ------------------------------------------------------------ SSE parsing

/// One Server-Sent Event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental parser for `text/event-stream` bodies (chunks may split lines).
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
}

impl SseParser {
    /// Feeds raw bytes and returns the events completed by them.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line).into_owned();
            if line.is_empty() {
                if !self.data.is_empty() || self.event.is_some() {
                    out.push(SseEvent {
                        event: self.event.take(),
                        data: std::mem::take(&mut self.data).join("\n"),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                self.data
                    .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
            } else if let Some(rest) = line.strip_prefix("event:") {
                self.event = Some(rest.trim().to_owned());
            }
        }
        out
    }
}

// ------------------------------------------------------------------ helpers

/// Looks for an executable in `extra_dirs` first and then in `PATH`, trying the
/// `PATHEXT` extensions on Windows. Never runs anything.
#[must_use]
pub fn find_executable(names: &[&str], extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = extra_dirs.to_vec();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let exts: Vec<String> = if cfg!(windows) {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
        let mut v: Vec<String> = pathext
            .split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        // Prefer real executables over shims.
        v.sort_by_key(|e| i32::from(e != ".exe"));
        v
    } else {
        vec![String::new()]
    };
    for dir in &dirs {
        for name in names {
            for ext in &exts {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Opens an `http(s)` URL in the default browser. Other schemes are refused.
///
/// # Errors
/// Fails if the scheme is not http/https or the opener cannot be started.
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "solo se abren URLs http(s)",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No shell: the URL goes as a single argument (like the official devkit).
        std::process::Command::new("rundll32")
            .arg("url.dll,FileProtocolHandler")
            .arg(url)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
    }
}

/// Formats Unix seconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC), no external crate.
#[must_use]
pub fn iso_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn iso_utc_known_values() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn browser_refuses_other_schemes() {
        assert!(open_in_browser("file:///c:/windows/system32/calc.exe").is_err());
        assert!(open_in_browser("javascript:alert(1)").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn idle_fires_once_after_timeout() {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let timer = IdleTimer::new(Duration::from_secs(300), move || {
            let c = c.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
            }
        });
        timer.touch();
        tokio::time::sleep(Duration::from_secs(299)).await;
        assert_eq!(count.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_secs(1_000)).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "no se repite sin actividad"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn touch_postpones_and_hold_pauses() {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let timer = IdleTimer::new(Duration::from_secs(300), move || {
            let c = c.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
            }
        });
        timer.touch();
        tokio::time::sleep(Duration::from_secs(200)).await;
        timer.touch();
        tokio::time::sleep(Duration::from_secs(200)).await;
        assert_eq!(count.load(Ordering::SeqCst), 0);
        {
            let _hold = timer.hold();
            tokio::time::sleep(Duration::from_secs(2_000)).await;
            assert_eq!(count.load(Ordering::SeqCst), 0, "en pausa no dispara");
        }
        tokio::time::sleep(Duration::from_secs(301)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sse_parser_handles_split_chunks() {
        let mut p = SseParser::default();
        assert!(p.push(b"data: {\"a\"").is_empty());
        let ev = p.push(b":1}\r\n\r\nevent: x\ndata: l1\ndata: l2\n\n");
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].data, "{\"a\":1}");
        assert_eq!(ev[1].event.as_deref(), Some("x"));
        assert_eq!(ev[1].data, "l1\nl2");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn child_is_placed_in_a_job_object() {
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "30", "127.0.0.1"]);
        let Ok(mut child) = spawn_managed(cmd) else {
            panic!("no se pudo lanzar ping");
        };
        assert!(child.in_job(), "el hijo no entró en el Job Object");
        assert!(child.id().is_some());
        child.kill().await;
    }

    #[test]
    fn find_executable_missing() {
        assert!(find_executable(&["definitivamente-no-existe-orion-xyz"], &[]).is_none());
    }
}
