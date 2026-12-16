//! Child-process hygiene shared by the adapters.
//!
//! - `adopt_current_process_into_job`: ORION joins a kill-on-close Job Object at
//!   startup; every child and grandchild inherits it (no spawn-then-assign gap).
//! - `spawn_managed`: starts a child with `kill_on_drop`, no console window and,
//!   on Windows, only if ORION is in that job, so the child dies with ORION
//!   even if ORION crashes.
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
//
// Decision (revision #9): ORION puts ITSELF into one Job Object with
// `KILL_ON_JOB_CLOSE` at startup (`adopt_current_process_into_job`). Every
// child, grandchild and so on inherits the job when it is created, so there is
// no window in which a child runs outside the job (the "spawn, then assign"
// race of the old design). `spawn_managed` refuses to start anything when the
// current process is not in that job, and checks the child afterwards.
//
// The job also has `BREAKAWAY_OK`, only so `open_in_browser` can start the
// user's browser outside it (a browser must not die when ORION exits).

#[cfg(windows)]
mod job {
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::core::{BOOL, PCWSTR};

    /// Owns a Job Object handle. Closing it kills every process in the job.
    struct Job(HANDLE);

    // SAFETY: a Job Object handle can be used and closed from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is valid and owned by us.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// The job of this process. Lives until the process ends.
    static PROCESS_JOB: OnceLock<Job> = OnceLock::new();

    fn create_and_adopt() -> windows::core::Result<Job> {
        // SAFETY: plain Win32 calls with valid arguments; the handle is closed
        // by `Drop` (also on the error paths below).
        unsafe {
            let job = Job(CreateJobObjectW(None, PCWSTR::null())?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(info).cast::<c_void>(),
                u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                    .unwrap_or(0),
            )?;
            AssignProcessToJobObject(job.0, GetCurrentProcess())?;
            Ok(job)
        }
    }

    /// Idempotent and safe from several threads. Nested jobs need Windows 8 or
    /// later. Exactly ONE job is ever created: closing a second one would kill
    /// this very process (it is in every job it joined).
    pub fn adopt_current_process() -> windows::core::Result<()> {
        static CREATING: Mutex<()> = Mutex::new(());
        let _guard = CREATING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if PROCESS_JOB.get().is_some() {
            return Ok(());
        }
        let job = create_and_adopt()?;
        let _ = PROCESS_JOB.set(job); // cannot fail: we hold the lock
        Ok(())
    }

    /// True when `process` is in ORION's job.
    pub fn process_in_job(process: HANDLE) -> bool {
        let Some(job) = PROCESS_JOB.get() else {
            return false;
        };
        let mut result = BOOL(0);
        // SAFETY: both handles are valid; `result` is a local out-parameter.
        // The job handle is explicit (a NULL job would match ANY job).
        let ok = unsafe { IsProcessInJob(process, Some(job.0), &mut result) };
        ok.is_ok() && result.as_bool()
    }

    pub fn current_process_in_job() -> bool {
        // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing.
        process_in_job(unsafe { GetCurrentProcess() })
    }
}

/// Puts the ORION process into a Job Object with kill-on-close. Call it once,
/// first thing at startup, before any child is spawned. Children and
/// grandchildren then die with ORION even if ORION crashes. Safe to call twice.
///
/// # Errors
/// The OS refuses (for example a parent job that forbids nested jobs). After an
/// error `spawn_managed` keeps refusing to start children.
pub fn adopt_current_process_into_job() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        job::adopt_current_process().map_err(|e| std::io::Error::other(e.to_string()))
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

// ------------------------------------------------------------- ManagedChild

/// A child process that cannot outlive ORION.
pub struct ManagedChild {
    child: Child,
}

impl ManagedChild {
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// True when the process is in ORION's kill-on-close Job Object. It always
    /// is for a `ManagedChild` on Windows: `spawn_managed` fails otherwise.
    #[must_use]
    pub fn in_job(&self) -> bool {
        #[cfg(windows)]
        {
            self.child
                .raw_handle()
                .is_some_and(|h| job::process_in_job(windows::Win32::Foundation::HANDLE(h)))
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

    /// Kills the process AND its descendants, and waits for it. Safe to call
    /// twice. Launcher shims (npm, Chocolatey...) start the real program as a
    /// child, so killing only the shim would leave the real one running.
    pub async fn kill(&mut self) {
        #[cfg(windows)]
        if let Some(pid) = self.child.id() {
            // The tree must be walked while the parent still exists.
            // (Not `run_capture`: that would call `kill` again.)
            let mut cmd = Command::new("taskkill");
            cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            if let Ok(mut killer) = cmd.spawn() {
                let _ = tokio::time::timeout(Duration::from_secs(8), killer.wait()).await;
            }
        }
        let _ = self.child.kill().await;
    }
}

/// Starts `cmd` as a managed child: stdio piped, no console window,
/// `kill_on_drop`, inside ORION's Job Object with kill-on-close (Windows).
///
/// # Errors
/// Fails when the process cannot be started, when ORION itself is not in its
/// Job Object (`adopt_current_process_into_job` was not called or failed), or
/// when the new child is not in the job (it is killed before returning).
pub fn spawn_managed(mut cmd: Command) -> std::io::Result<ManagedChild> {
    #[cfg(windows)]
    if !job::current_process_in_job() {
        return Err(std::io::Error::other(
            "ORION no está dentro de su Job Object: llama a adopt_current_process_into_job() al arrancar",
        ));
    }
    cmd.kill_on_drop(true);
    cmd.stdin(std::process::Stdio::piped());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let child = cmd.spawn()?;
    let managed = ManagedChild { child };
    #[cfg(windows)]
    if !managed.in_job() {
        // `kill_on_drop` kills it when `managed` is dropped just below.
        return Err(std::io::Error::other(
            "el proceso hijo no quedó en el Job Object; se cancela",
        ));
    }
    Ok(managed)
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
        // The browser must outlive ORION, so it leaves ORION's kill-on-close
        // job (`BREAKAWAY_OK`). If the OS refuses breakaway, start it normally.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        let start = |flags: u32| {
            // No shell: the URL goes as a single argument (like the official devkit).
            std::process::Command::new("rundll32")
                .arg("url.dll,FileProtocolHandler")
                .arg(url)
                .creation_flags(flags)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map(|_| ())
        };
        start(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(CREATE_NO_WINDOW))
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
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt: {e}"));
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt (2.ª vez): {e}"));
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "30", "127.0.0.1"]);
        let Ok(mut child) = spawn_managed(cmd) else {
            panic!("no se pudo lanzar ping");
        };
        assert!(child.in_job(), "el hijo no entró en el Job Object");
        assert!(child.id().is_some());
        child.kill().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn run_capture_runs_inside_the_job() {
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt: {e}"));
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "echo", "hola"]);
        let out = run_capture(cmd, Duration::from_secs(10)).await;
        assert!(out.is_some_and(|o| o.success && o.stdout.contains("hola")));
    }

    #[test]
    fn find_executable_missing() {
        assert!(find_executable(&["definitivamente-no-existe-orion-xyz"], &[]).is_none());
    }
}
