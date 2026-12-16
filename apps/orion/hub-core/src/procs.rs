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

/// Deadlines inside `ManagedChild::kill`: together they stay under the 10 s
/// that `Lifecycle::shutdown` allows.
#[cfg(windows)]
const TASKKILL_WAIT: Duration = Duration::from_secs(5);
const CHILD_WAIT: Duration = Duration::from_secs(3);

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
// The job has NO `BREAKAWAY_OK`: nothing can leave it. `open_in_browser`
// does not need to: it asks the user's shell (`explorer.exe <url>`) to open the
// URL, so the browser is started by the shell and never joins the job.

#[cfg(windows)]
mod job {
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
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
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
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

    /// True when `process` is in ORION's job. An error counts as "no"; use
    /// `try_process_in_job` when the difference matters.
    pub fn process_in_job(process: HANDLE) -> bool {
        try_process_in_job(process).unwrap_or(false)
    }

    /// `Err` when the OS could not answer (or there is no job yet).
    pub fn try_process_in_job(process: HANDLE) -> Result<bool, String> {
        let Some(job) = PROCESS_JOB.get() else {
            return Err("ORION no tiene job".into());
        };
        let mut result = BOOL(0);
        // SAFETY: both handles are valid; `result` is a local out-parameter.
        // The job handle is explicit (a NULL job would match ANY job).
        unsafe { IsProcessInJob(process, Some(job.0), &mut result) }
            .map_err(|e| format!("IsProcessInJob falló: {e}"))?;
        Ok(result.as_bool())
    }

    /// What a test learned about a PID.
    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    pub enum PidJob {
        InJob,
        NotInJob,
        /// The process ended (exit code is not STILL_ACTIVE).
        Gone,
        /// Could not find out: never read as "not in the job".
        Error(String),
    }

    /// Test helper: a handle to a process, opened once and kept, so that a
    /// later check cannot hit another process that reused the PID.
    #[cfg(test)]
    pub struct ProcHandle(HANDLE);

    #[cfg(test)]
    impl ProcHandle {
        pub fn open(pid: u32) -> Result<Self, String> {
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            };
            // SAFETY: plain Win32 call; the handle is closed in `Drop`.
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                .map(Self)
                .map_err(|e| format!("OpenProcess falló: {e}"))
        }

        /// Alive? `Err` when the OS could not answer. Asked on the kept handle.
        pub fn is_alive(&self) -> Result<bool, String> {
            use windows::Win32::System::Threading::GetExitCodeProcess;
            const STILL_ACTIVE: u32 = 259;
            let mut code = 0u32;
            // SAFETY: the handle is valid until `Drop`; `code` is a local out-parameter.
            unsafe { GetExitCodeProcess(self.0, &mut code) }
                .map_err(|e| format!("GetExitCodeProcess falló: {e}"))?;
            Ok(code == STILL_ACTIVE)
        }

        /// Alive and in THE CALLING PROCESS's job (the one it adopted itself)?
        /// Only meaningful in a process that called
        /// `adopt_current_process_into_job`: ask it from the auxiliary process,
        /// never from a parent that has another job (or none).
        pub fn state(&self) -> PidJob {
            match self.is_alive() {
                Err(e) => PidJob::Error(e),
                Ok(false) => PidJob::Gone,
                Ok(true) => match try_process_in_job(self.0) {
                    Ok(true) => PidJob::InJob,
                    Ok(false) => PidJob::NotInJob,
                    Err(e) => PidJob::Error(e),
                },
            }
        }
    }

    #[cfg(test)]
    impl Drop for ProcHandle {
        fn drop(&mut self) {
            // SAFETY: the handle is valid and owned by us.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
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
    ///
    /// # Errors
    /// The tree kill (`taskkill /T /F`) did not succeed, or the process is
    /// still there afterwards. The direct child is always attacked too.
    pub async fn kill(&mut self) -> std::io::Result<()> {
        let Some(pid) = self.child.id() else {
            return Ok(()); // already reaped
        };
        #[cfg(windows)]
        let tree_error: Option<String> = {
            // The tree must be walked while the parent still exists.
            // (Not `run_capture`: that would call `kill` again.)
            let mut cmd = Command::new("taskkill");
            cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            match cmd.spawn() {
                Ok(mut killer) => match tokio::time::timeout(TASKKILL_WAIT, killer.wait()).await {
                    Ok(Ok(status)) if status.success() => None,
                    Ok(Ok(status)) => Some(format!(
                        "taskkill terminó con código {}",
                        status.code().map_or_else(|| "?".into(), |c| c.to_string())
                    )),
                    Ok(Err(e)) => Some(format!("taskkill falló: {e}")),
                    Err(_) => Some("taskkill no terminó a tiempo".into()),
                },
                Err(e) => Some(format!("no se pudo lanzar taskkill: {e}")),
            }
        };
        #[cfg(not(windows))]
        let tree_error: Option<String> = None;
        // Always attack the direct child as well, then wait for it WITH a
        // deadline (an unkillable process must not hang the caller).
        let direct = self.child.start_kill();
        let waited = tokio::time::timeout(CHILD_WAIT, self.child.wait()).await;
        let gone = matches!(waited, Ok(Ok(_))) || matches!(self.child.try_wait(), Ok(Some(_)));
        match (tree_error, direct, gone) {
            (Some(why), _, _) => Err(std::io::Error::other(format!(
                "no se pudo terminar el árbol de procesos {pid}: {why}"
            ))),
            // Confirmed dead is what matters, even if the second kill found
            // nothing left to kill.
            (None, _, true) => Ok(()),
            (None, Err(e), false) => Err(e),
            (None, Ok(()), false) => Err(std::io::Error::other(format!(
                "el proceso {pid} sigue vivo tras matarlo (plazo vencido)"
            ))),
        }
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
        let _ = child.kill().await; // nothing to report to: the call already failed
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
    find_executables(names, extra_dirs).into_iter().next()
}

/// Every executable `find_executable` would see, in the same order (never
/// runs anything, no duplicates). Lets a caller pick the first compatible one.
#[must_use]
pub fn find_executables(names: &[&str], extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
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
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in &dirs {
        for name in names {
            for ext in &exts {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() && !found.contains(&candidate) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

/// Opens an `http(s)` URL in the default browser. Other schemes are refused.
///
/// On Windows the URL is handed to the user's shell (`explorer.exe <url>`, no
/// cmd, no PowerShell): the browser is started by the shell, not by ORION, so
/// it is NOT in ORION's kill-on-close job and survives ORION.
///
/// # Errors
/// Fails if the URL is not a valid http/https URL or the opener cannot start.
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    let invalid = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, m.to_owned());
    let parsed = reqwest::Url::parse(url).map_err(|_| invalid("URL no válida"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(invalid("solo se abren URLs http(s)"));
    }
    // The normalized form: percent-encoded, no spaces, quotes or control chars.
    let url = parsed.as_str();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot")
            .ok_or_else(|| std::io::Error::other("SystemRoot no definido"))?;
        let explorer = PathBuf::from(root).join("explorer.exe");
        std::process::Command::new(explorer)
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
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt: {e}"));
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt (2.ª vez): {e}"));
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "30", "127.0.0.1"]);
        let Ok(mut child) = spawn_managed(cmd) else {
            panic!("no se pudo lanzar ping");
        };
        assert!(child.in_job(), "el hijo no entró en el Job Object");
        assert!(child.id().is_some());
        assert!(child.kill().await.is_ok());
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

    // ---- live check (manual): the browser opened by `open_in_browser` must NOT
    // be in ORION's job and must survive the opener. Run with:
    //   cargo test -p orion-hub-core --lib live_browser -- --ignored --nocapture
    // It opens your default browser on http://127.0.0.1:<port>/orion-test.

    #[cfg(windows)]
    fn netstat_pid(client_port: u16, server_port: u16) -> Option<u32> {
        let out = std::process::Command::new("netstat")
            .args(["-ano", "-p", "tcp"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let local = format!("127.0.0.1:{client_port}");
        let remote = format!("127.0.0.1:{server_port}");
        text.lines().find_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            (c.len() >= 5 && c[1] == local && c[2] == remote)
                .then(|| c[4].parse::<u32>().ok())
                .flatten()
        })
    }

    /// Child half: joins the job, opens the browser on a one-time URL, checks
    /// against ITS OWN job that the browser is outside it, reports
    /// `RESULT pid=.. job=in|out|err:..` and stays alive until the parent closes its stdin (so the
    /// parent can open a handle to the browser while this process still exists).
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "abre el navegador; se lanza desde live_browser_survives_the_job"]
    async fn live_browser_child() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Some(token) = std::env::var_os("ORION_LIVE_BROWSER_CHILD") else {
            return;
        };
        let token = token.to_string_lossy().into_owned();
        adopt_current_process_into_job().unwrap_or_else(|e| panic!("adopt: {e}"));
        assert!(job::current_process_in_job());
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap_or_else(|e| panic!("bind: {e}"));
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let path = format!("/orion-test/{token}");
        open_in_browser(&format!("http://127.0.0.1:{port}{path}"))
            .unwrap_or_else(|e| panic!("open: {e}"));
        // Only a request for the unique path counts; anything else is dropped.
        let wait = async {
            loop {
                let Ok((mut stream, peer)) = listener.accept().await else {
                    return None;
                };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let wanted = format!("GET {path} ");
                if !head.starts_with(&wanted) {
                    let _ = stream.shutdown().await;
                    continue;
                }
                return Some((stream, peer));
            }
        };
        let Ok(Some((mut stream, peer))) =
            tokio::time::timeout(Duration::from_secs(40), wait).await
        else {
            println!("RESULT no_connection");
            return;
        };
        let pid = netstat_pid(peer.port(), port);
        // The check against the job happens HERE, in the process that owns it
        // (the parent has a different job): on a handle opened right away.
        let job_state = pid.map(|p| {
            job::ProcHandle::open(p).map_or_else(
                |e| format!("err:{}", e.replace(' ', "_")),
                |h| match h.state() {
                    job::PidJob::InJob => "in".to_owned(),
                    job::PidJob::NotInJob => "out".to_owned(),
                    other => format!("err:{other:?}").replace(' ', "_"),
                },
            )
        });
        let body = "<h1>ORION test</h1><p>Puedes cerrar esta pestana.</p>";
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        let _ = stream.shutdown().await;
        match pid {
            Some(pid) => println!(
                "RESULT pid={pid} job={}",
                job_state.unwrap_or_else(|| "err:sin_estado".into())
            ),
            None => println!("RESULT pid_unknown"),
        }
        // Stay alive until the parent has its handle (it closes our stdin), then
        // exit and let the job close (kill-on-close), like a crashed ORION.
        let _ = tokio::task::spawn_blocking(|| {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        })
        .await;
    }

    /// Parent half: runs the child, opens a handle to the browser while the
    /// child still lives, then checks on that handle that the browser outlived it.
    #[cfg(windows)]
    #[test]
    #[ignore = "abre el navegador del usuario; ejecutar a mano"]
    fn live_browser_survives_the_job() {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let exe = std::env::current_exe().unwrap_or_else(|e| panic!("exe: {e}"));
        let mut token_bytes = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut token_bytes);
        let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut child = std::process::Command::new(exe)
            .args([
                "--ignored",
                "--exact",
                "procs::tests::live_browser_child",
                "--nocapture",
            ])
            .env("ORION_LIVE_BROWSER_CHILD", &token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("child: {e}"));
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("sin stdout"));
        let line = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .find(|l| l.starts_with("RESULT"))
            .unwrap_or_else(|| panic!("sin RESULT"));
        println!("{line}");
        let pid: u32 = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("pid="))
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("no se identificó el navegador: {line}"));
        // The job check was done by the auxiliary process (it owns the job).
        assert!(
            line.contains("job=out"),
            "el navegador {pid} no está fuera del job del auxiliar: {line}"
        );
        // The handle is taken BEFORE the child ends and is the only thing used
        // from here on, and only to see that the browser is alive.
        let browser = job::ProcHandle::open(pid).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(browser.is_alive(), Ok(true), "el navegador {pid} no vive");
        // Closing stdin lets the child end; its job closes with it.
        drop(child.stdin.take());
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(
            browser.is_alive(),
            Ok(true),
            "el navegador {pid} no sigue vivo tras cerrar el job"
        );
        println!("BROWSER pid={pid} sigue vivo tras cerrar el proceso que lo abrió");
    }
}
