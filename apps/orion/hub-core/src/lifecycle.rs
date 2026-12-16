//! Life cycle of one child-process server (OpenCode, Codex app-server).
//!
//! Every start and every stop runs in a DETACHED task (`tokio::spawn`). The
//! callers (`send`, `models`, `shutdown`, the idle timer...) only wait for it,
//! and that wait can be cancelled or abandoned at any point without losing the
//! outcome: the task writes the final state (`Idle` or `StopFailed`) BEFORE it
//! signals anybody.
//!
//! The state lives in a `std::sync::Mutex` that is never held across an
//! `.await`. Waiting uses a `watch` counter subscribed BEFORE the state is read,
//! so no change can be missed.
//!
//! ```text
//! Idle --acquire--> Starting --ok--> Running --stop/unhealthy--> Stopping --ok--> Idle
//!                      |                                            |
//!                      +--stop unconfirmed--> StopFailed <--failed--+
//! ```
//!
//! `StopFailed` is terminal: a process may still be alive, so nothing new is
//! started (the Job Object kills whatever is left when ORION exits).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::sync::watch;

use crate::provider::{ProviderError, ProviderResult};

/// How long `shutdown()` waits for a stop before it gives up and marks
/// `StopFailed`.
pub const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(10);
/// Longest a detached stop task may run (the child's own kill has deadlines
/// well under this one).
pub const STOP_TASK_DEADLINE: Duration = Duration::from_secs(20);

/// Something that owns a process (tree) and can stop it.
pub trait Stoppable: Send + Sync + 'static {
    /// Kills the process tree. True only when it is confirmed dead.
    fn stop(&self) -> BoxFuture<'_, bool>;
}

/// Why a start did not produce a server.
pub struct StartError {
    pub error: ProviderError,
    /// A process was spawned and could not be confirmed dead.
    pub unconfirmed: bool,
}

impl From<ProviderError> for StartError {
    fn from(error: ProviderError) -> Self {
        Self {
            error,
            unconfirmed: false,
        }
    }
}

enum State<T> {
    Idle,
    /// `stop_after`: a stop was requested meanwhile; the new server is stopped
    /// as soon as it exists.
    Starting {
        stop_after: bool,
    },
    Running(Arc<T>),
    Stopping,
    StopFailed,
}

pub struct Lifecycle<T: Stoppable> {
    /// Subject of the error text: "el servidor de OpenCode".
    what: &'static str,
    state: Mutex<State<T>>,
    tx: watch::Sender<u64>,
    shutdown_ms: AtomicU64,
    stop_ms: AtomicU64,
}

/// Dropped without `disarm` (panic, runtime shutdown): fail closed.
struct Poison<T: Stoppable>(Option<Arc<Lifecycle<T>>>);

impl<T: Stoppable> Poison<T> {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl<T: Stoppable> Drop for Poison<T> {
    fn drop(&mut self) {
        if let Some(lc) = self.0.take() {
            *lc.lock() = State::StopFailed;
            lc.bump();
        }
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl<T: Stoppable> Lifecycle<T> {
    #[must_use]
    pub fn new(what: &'static str) -> Arc<Self> {
        Arc::new(Self {
            what,
            state: Mutex::new(State::Idle),
            tx: watch::channel(0).0,
            shutdown_ms: AtomicU64::new(millis(SHUTDOWN_DEADLINE)),
            stop_ms: AtomicU64::new(millis(STOP_TASK_DEADLINE)),
        })
    }

    /// Changes the deadlines (tests).
    pub fn set_deadlines(&self, shutdown: Duration, stop_task: Duration) {
        self.shutdown_ms.store(millis(shutdown), Ordering::SeqCst);
        self.stop_ms.store(millis(stop_task), Ordering::SeqCst);
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.tx.send_modify(|v| *v = v.wrapping_add(1));
    }

    /// A process could not be confirmed dead.
    pub fn is_failed(&self) -> bool {
        matches!(*self.lock(), State::StopFailed)
    }

    /// The running server, if any (does not start anything).
    pub fn current(&self) -> Option<Arc<T>> {
        match &*self.lock() {
            State::Running(s) => Some(s.clone()),
            _ => None,
        }
    }

    pub fn unconfirmed(&self) -> ProviderError {
        ProviderError::StopUnconfirmed(format!("no se pudo confirmar que {} se detuvo", self.what))
    }

    /// Registers an already running server (tests).
    pub fn install(&self, server: Arc<T>) {
        *self.lock() = State::Running(server);
        self.bump();
    }

    /// Returns the running, healthy server; starts one when there is none.
    /// Cancelling this future never loses an outcome: starts and stops are
    /// detached. Fails with `StopUnconfirmed` once a stop failed.
    ///
    /// # Errors
    /// `StopUnconfirmed` after a failed stop, `Cancelled` when a shutdown
    /// overtook the start, or whatever `start` returned.
    pub async fn acquire<S, H>(self: &Arc<Self>, start: S, healthy: H) -> ProviderResult<Arc<T>>
    where
        S: Fn() -> BoxFuture<'static, Result<Arc<T>, StartError>>,
        H: Fn(Arc<T>) -> BoxFuture<'static, bool>,
    {
        enum Step<T> {
            Wait,
            Check(Arc<T>),
            Start,
        }
        loop {
            // Subscribed BEFORE reading the state: a change in between is seen.
            let mut rx = self.tx.subscribe();
            let step = {
                let mut st = self.lock();
                match &*st {
                    State::StopFailed => return Err(self.unconfirmed()),
                    State::Stopping | State::Starting { .. } => Step::Wait,
                    State::Running(s) => Step::Check(s.clone()),
                    State::Idle => {
                        *st = State::Starting { stop_after: false };
                        Step::Start
                    }
                }
            };
            match step {
                Step::Wait => {
                    let _ = rx.changed().await;
                }
                Step::Check(server) => {
                    if healthy(server.clone()).await {
                        return Ok(server);
                    }
                    // Replace it: stop in a detached task, then look again.
                    self.stop_if_current(&server);
                }
                Step::Start => {
                    let fut = start();
                    let me = self.clone();
                    let task = tokio::spawn(async move { me.run_start(fut).await });
                    return task.await.unwrap_or_else(|_| {
                        Err(ProviderError::Protocol(
                            "el arranque falló internamente".into(),
                        ))
                    });
                }
            }
        }
    }

    /// Body of the detached start task.
    async fn run_start(
        self: Arc<Self>,
        fut: BoxFuture<'static, Result<Arc<T>, StartError>>,
    ) -> ProviderResult<Arc<T>> {
        let mut poison = Poison(Some(self.clone()));
        let result = fut.await;
        let out = {
            let mut st = self.lock();
            match result {
                Ok(server) => match &*st {
                    State::Starting { stop_after: false } => {
                        *st = State::Running(server.clone());
                        Ok(server)
                    }
                    State::Starting { stop_after: true } => {
                        *st = State::Stopping;
                        self.spawn_stop(server);
                        Err(ProviderError::Cancelled)
                    }
                    _ => {
                        // The state was already given up on (`StopFailed`):
                        // kill the newcomer anyway; the state stays as it is.
                        self.spawn_stop(server);
                        Err(self.unconfirmed())
                    }
                },
                Err(e) => {
                    if e.unconfirmed {
                        *st = State::StopFailed;
                        Err(self.unconfirmed())
                    } else {
                        if matches!(*st, State::Starting { .. }) {
                            *st = State::Idle;
                        }
                        Err(e.error)
                    }
                }
            }
        };
        self.bump();
        poison.disarm();
        out
    }

    /// Spawns the detached stop of `server`. The caller has already moved the
    /// state to `Stopping`. The task records the result, only if the state is
    /// still `Stopping` (`StopFailed` is never undone), and then signals.
    fn spawn_stop(self: &Arc<Self>, server: Arc<T>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut poison = Poison(Some(me.clone()));
            let limit = Duration::from_millis(me.stop_ms.load(Ordering::SeqCst));
            let confirmed = tokio::time::timeout(limit, server.stop())
                .await
                .unwrap_or(false);
            {
                let mut st = me.lock();
                if matches!(*st, State::Stopping) {
                    *st = if confirmed {
                        State::Idle
                    } else {
                        State::StopFailed
                    };
                }
            }
            me.bump();
            poison.disarm();
        });
    }

    fn stop_if_current(self: &Arc<Self>, server: &Arc<T>) {
        {
            let mut st = self.lock();
            if matches!(&*st, State::Running(cur) if Arc::ptr_eq(cur, server)) {
                *st = State::Stopping;
                self.spawn_stop(server.clone());
            }
        }
        self.bump();
    }

    /// Asks for a stop without waiting: a running server goes to `Stopping`; a
    /// starting one is stopped as soon as it exists.
    pub fn request_stop(self: &Arc<Self>) {
        {
            let mut st = self.lock();
            match &mut *st {
                State::Running(s) => {
                    let server = s.clone();
                    *st = State::Stopping;
                    self.spawn_stop(server);
                }
                State::Starting { stop_after } => *stop_after = true,
                State::Idle | State::Stopping | State::StopFailed => {}
            }
        }
        self.bump();
    }

    /// Stops whatever is running and waits for it, with a deadline of its own
    /// that nothing can lengthen. If it expires the state becomes `StopFailed`
    /// and this returns (the Job Object kills the rest when ORION exits).
    pub async fn shutdown(self: &Arc<Self>) {
        self.request_stop();
        let limit = Duration::from_millis(self.shutdown_ms.load(Ordering::SeqCst));
        if tokio::time::timeout(limit, self.wait_settled())
            .await
            .is_err()
        {
            {
                let mut st = self.lock();
                if !matches!(*st, State::Idle) {
                    *st = State::StopFailed;
                }
            }
            self.bump();
        }
    }

    async fn wait_settled(self: &Arc<Self>) {
        loop {
            let mut rx = self.tx.subscribe();
            let running = {
                match &*self.lock() {
                    State::Idle | State::StopFailed => return,
                    State::Running(_) => true,
                    State::Starting { .. } | State::Stopping => false,
                }
            };
            if running {
                self.request_stop();
            } else {
                let _ = rx.changed().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tokio::sync::Notify;

    /// A server whose stop is driven by the test through two gates.
    #[derive(Default)]
    struct Fake {
        stop_started: Notify,
        release: Notify,
        confirmed: AtomicBool,
        stops: AtomicUsize,
    }

    impl Stoppable for Fake {
        fn stop(&self) -> BoxFuture<'_, bool> {
            Box::pin(async move {
                self.stops.fetch_add(1, Ordering::SeqCst);
                self.stop_started.notify_one();
                self.release.notified().await;
                self.confirmed.load(Ordering::SeqCst)
            })
        }
    }

    fn unhealthy(_: Arc<Fake>) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }

    fn not_installed() -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
        Box::pin(async { Err(ProviderError::NotInstalled("no está".into()).into()) })
    }

    /// Guard: nothing in these tests may hang.
    async fn within<F: std::future::Future>(f: F) -> F::Output {
        match tokio::time::timeout(Duration::from_secs(30), f).await {
            Ok(v) => v,
            Err(_) => panic!("interbloqueo: no terminó a tiempo"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_replacement_with_a_failing_stop_is_not_lost() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        lc.install(fake.clone());
        let starts = Arc::new(AtomicUsize::new(0));
        let counter = starts.clone();
        let start = move || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            counter.fetch_add(1, Ordering::SeqCst);
            not_installed()
        };
        // The caller is cancelled while the (slow) stop runs.
        within(async {
            tokio::select! {
                r = lc.acquire(&start, unhealthy) => panic!("no debía terminar: {:?}", r.err()),
                () = fake.stop_started.notified() => {}
            }
        })
        .await;
        fake.release.notify_one(); // fails: `confirmed` is false
        within(lc.shutdown()).await; // waits for the detached stop to finish
        assert!(lc.is_failed());
        let r = within(lc.acquire(&start, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::StopUnconfirmed(_))));
        assert_eq!(starts.load(Ordering::SeqCst), 0, "no arrancó nada");
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_returns_within_its_deadline_and_fails_closed() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        lc.set_deadlines(Duration::from_secs(1), Duration::from_secs(60));
        let fake = Arc::new(Fake::default());
        lc.install(fake.clone());
        // The stop never finishes (nobody releases the gate).
        let begun = tokio::time::Instant::now();
        within(lc.shutdown()).await;
        assert!(begun.elapsed() < Duration::from_secs(3));
        assert!(lc.is_failed());
        // A late success does not undo it.
        fake.confirmed.store(true, Ordering::SeqCst);
        fake.release.notify_one();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(lc.is_failed());
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_and_a_stopping_send_both_finish() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        fake.confirmed.store(true, Ordering::SeqCst);
        lc.install(fake.clone());
        let sender = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.acquire(not_installed, unhealthy).await.err() })
        };
        within(fake.stop_started.notified()).await;
        let closer = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.shutdown().await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.release.notify_one();
        let sent = within(sender).await;
        assert!(matches!(sent, Ok(Some(ProviderError::NotInstalled(_)))));
        assert!(within(closer).await.is_ok());
        assert!(!lc.is_failed());
        assert_eq!(fake.stops.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_shutdown_during_a_start_stops_the_new_server() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        fake.confirmed.store(true, Ordering::SeqCst);
        fake.release.notify_one(); // its stop will finish at once
        let gate = Arc::new(Notify::new());
        let (g, f) = (gate.clone(), fake.clone());
        let start = move || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            let (g, f) = (g.clone(), f.clone());
            Box::pin(async move {
                g.notified().await;
                Ok(f)
            })
        };
        let acquirer = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.acquire(start, unhealthy).await.err() })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let closer = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.shutdown().await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        gate.notify_one();
        assert!(matches!(
            within(acquirer).await,
            Ok(Some(ProviderError::Cancelled))
        ));
        assert!(within(closer).await.is_ok());
        assert_eq!(fake.stops.load(Ordering::SeqCst), 1);
        assert!(!lc.is_failed());
        assert!(lc.current().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_acquire_still_registers_the_started_server() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        let gate = Arc::new(Notify::new());
        let (g, f) = (gate.clone(), fake.clone());
        let start = move || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            let (g, f) = (g.clone(), f.clone());
            Box::pin(async move {
                g.notified().await;
                Ok(f)
            })
        };
        let _ =
            tokio::time::timeout(Duration::from_millis(10), lc.acquire(&start, unhealthy)).await;
        gate.notify_one();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(lc.current().is_some());
    }
}
