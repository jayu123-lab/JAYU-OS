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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
/// Longest a detached start task may run. The adapters keep their own, shorter
/// budget (and clean up their child); this one is only the backstop.
pub const START_DEADLINE: Duration = Duration::from_secs(30);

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
    start_ms: AtomicU64,
    /// A start spawned a process that is not yet confirmed dead (set and
    /// cleared by the adapter's start code through `note_spawned`/`note_reaped`).
    spawned: AtomicBool,
}

/// Dropped without `disarm` (panic, runtime shutdown): fail closed.
struct Poison<T: Stoppable>(Option<Arc<Lifecycle<T>>>);

impl<T: Stoppable> Poison<T> {
    /// Armed guard. Build it BEFORE taking the state lock (it locks when it
    /// fires) and before registering `Starting`/`Stopping`.
    fn new(lc: &Arc<Lifecycle<T>>) -> Self {
        Self(Some(lc.clone()))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }

    fn disarm_owned(mut self) {
        self.disarm();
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
            start_ms: AtomicU64::new(millis(START_DEADLINE)),
            spawned: AtomicBool::new(false),
        })
    }

    /// Changes the deadlines (tests).
    pub fn set_deadlines(&self, shutdown: Duration, stop_task: Duration) {
        self.shutdown_ms.store(millis(shutdown), Ordering::SeqCst);
        self.stop_ms.store(millis(stop_task), Ordering::SeqCst);
    }

    /// Changes the deadline of a start (tests).
    pub fn set_start_deadline(&self, start: Duration) {
        self.start_ms.store(millis(start), Ordering::SeqCst);
    }

    /// The start code spawned a process (call right after the spawn).
    pub fn note_spawned(&self) {
        self.spawned.store(true, Ordering::SeqCst);
    }

    /// The start code confirmed that process dead.
    pub fn note_reaped(&self) {
        self.spawned.store(false, Ordering::SeqCst);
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

    /// True while `server` is the one the life cycle considers running. A stop
    /// that began after a health check makes this false: callers re-check it
    /// right before anything that must not reach a stopping server.
    pub fn is_current(&self, server: &Arc<T>) -> bool {
        matches!(&*self.lock(), State::Running(cur) if Arc::ptr_eq(cur, server))
    }

    /// Nothing runs and nothing is being started or stopped (tests).
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        matches!(*self.lock(), State::Idle)
    }

    /// Registers an already running server (tests).
    #[cfg(test)]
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
        enum Step<T: Stoppable> {
            Wait,
            Check(Arc<T>),
            /// Carries the armed guard: a panic or a drop before the start task
            /// first runs leaves `StopFailed`, never a stuck `Starting`.
            Start(Poison<T>),
        }
        // Only a call that finds `Idle` on its very first look may start a
        // server (there is no automatic replacement). A call that
        // had to wait (or checked an instance that was then stopped by someone
        // else) fails instead: the instance it relied on is gone and nobody
        // asked it to start another one.
        let mut first = true;
        loop {
            let may_start = first;
            first = false;
            // Subscribed BEFORE reading the state: a change in between is seen.
            let mut rx = self.tx.subscribe();
            let step = {
                // Declared before the lock: it locks when it fires.
                let mut guard = Poison::new(self);
                let mut st = self.lock();
                match &*st {
                    State::StopFailed => {
                        guard.disarm();
                        return Err(self.unconfirmed());
                    }
                    State::Stopping | State::Starting { .. } => {
                        guard.disarm();
                        Step::Wait
                    }
                    State::Running(s) => {
                        let s = s.clone();
                        guard.disarm();
                        Step::Check(s)
                    }
                    State::Idle => {
                        if !may_start {
                            guard.disarm();
                            return Err(ProviderError::Blocked(format!(
                                "el servidor de {} se detuvo; vuelve a intentarlo",
                                self.what
                            )));
                        }
                        *st = State::Starting { stop_after: false };
                        Step::Start(guard)
                    }
                }
            };
            match step {
                Step::Wait => {
                    let _ = rx.changed().await;
                }
                Step::Check(server) => {
                    if healthy(server.clone()).await {
                        // A stop may have begun while the check ran: only a
                        // server that is STILL the running one is handed out.
                        // Otherwise look at the state again (Stopping waits,
                        // StopFailed fails, another server is checked).
                        if self.is_current(&server) {
                            return Ok(server);
                        }
                        continue;
                    }
                    // BLOQUEO (auditoría final 9e3b69f, hallazgo A): no hay
                    // sustitución automática. Un servidor que no responde bien
                    // se detiene (tarea desacoplada) y esta llamada termina;
                    // solo una llamada NUEVA que encuentre `Idle` arranca otro.
                    let _ = self.stop_if_current(&server);
                    return Err(ProviderError::Blocked(format!(
                        "el servidor de {} no respondía bien y se ha detenido; vuelve a intentarlo",
                        self.what
                    )));
                }
                Step::Start(poison) => {
                    let fut = start();
                    let me = self.clone();
                    let task = tokio::spawn(async move { me.run_start(fut, poison).await });
                    return task.await.unwrap_or_else(|_| {
                        Err(ProviderError::Protocol(
                            "el arranque falló internamente".into(),
                        ))
                    });
                }
            }
        }
    }

    /// Body of the detached start task. `poison` is armed by the caller.
    async fn run_start(
        self: Arc<Self>,
        fut: BoxFuture<'static, Result<Arc<T>, StartError>>,
        mut poison: Poison<T>,
    ) -> ProviderResult<Arc<T>> {
        self.spawned.store(false, Ordering::SeqCst);
        let limit = Duration::from_millis(self.start_ms.load(Ordering::SeqCst));
        let result = match tokio::time::timeout(limit, fut).await {
            Ok(r) => r,
            // Backstop: the future (and the child it owned) is dropped. A
            // process that was spawned and not confirmed dead blocks the state.
            Err(_) => Err(StartError {
                error: ProviderError::Protocol(format!("{} no arrancó a tiempo", self.what)),
                unconfirmed: self.spawned.load(Ordering::SeqCst),
            }),
        };
        // Declared before the lock, see `Poison::new`.
        let stop_guard = Poison::new(&self);
        let (out, to_stop) = {
            let mut st = self.lock();
            match result {
                Ok(server) => match &*st {
                    State::Starting { stop_after: false } => {
                        *st = State::Running(server.clone());
                        (Ok(server), None)
                    }
                    State::Starting { stop_after: true } => {
                        *st = State::Stopping;
                        (Err(ProviderError::Cancelled), Some(server))
                    }
                    _ => {
                        // The state was already given up on (`StopFailed`):
                        // kill the newcomer anyway; the state stays as it is.
                        (Err(self.unconfirmed()), Some(server))
                    }
                },
                Err(e) => {
                    if e.unconfirmed {
                        *st = State::StopFailed;
                        (Err(self.unconfirmed()), None)
                    } else {
                        if matches!(*st, State::Starting { .. }) {
                            *st = State::Idle;
                        }
                        (Err(e.error), None)
                    }
                }
            }
        };
        match to_stop {
            Some(server) => self.spawn_stop(server, stop_guard),
            None => stop_guard.disarm_owned(),
        }
        self.bump();
        poison.disarm();
        out
    }

    /// Spawns the detached stop of `server`. The caller has already moved the
    /// state to `Stopping` (and holds no lock). `guard` was armed before that.
    /// The task records the result, only if the state is still `Stopping`
    /// (`StopFailed` is never undone), and then signals.
    fn spawn_stop(self: &Arc<Self>, server: Arc<T>, guard: Poison<T>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut poison = guard;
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

    fn stop_if_current(self: &Arc<Self>, server: &Arc<T>) -> bool {
        self.stop_current_if_inner(|cur| Arc::ptr_eq(cur, server))
    }

    /// Moves the running server to `Stopping` (detached stop) when `pred` holds.
    pub fn stop_current_if(self: &Arc<Self>, pred: impl Fn(&Arc<T>) -> bool) {
        self.stop_current_if_inner(pred);
    }

    /// Same; true when this call is the one that began the stop.
    fn stop_current_if_inner(self: &Arc<Self>, pred: impl Fn(&Arc<T>) -> bool) -> bool {
        let guard = Poison::new(self);
        let to_stop = {
            let mut st = self.lock();
            match &*st {
                State::Running(cur) if pred(cur) => {
                    let server = cur.clone();
                    *st = State::Stopping;
                    Some(server)
                }
                _ => None,
            }
        };
        let began = to_stop.is_some();
        match to_stop {
            Some(server) => self.spawn_stop(server, guard),
            None => guard.disarm_owned(),
        }
        self.bump();
        began
    }

    /// Asks for a stop without waiting: a running server goes to `Stopping`; a
    /// starting one is stopped as soon as it exists.
    pub fn request_stop(self: &Arc<Self>) {
        let guard = Poison::new(self);
        let to_stop = {
            let mut st = self.lock();
            match &mut *st {
                State::Running(s) => {
                    let server = s.clone();
                    *st = State::Stopping;
                    Some(server)
                }
                State::Starting { stop_after } => {
                    *stop_after = true;
                    None
                }
                State::Idle | State::Stopping | State::StopFailed => None,
            }
        };
        match to_stop {
            Some(server) => self.spawn_stop(server, guard),
            None => guard.disarm_owned(),
        }
        self.bump();
    }

    /// Stops whatever is running and waits for it, with a deadline of its own
    /// that nothing can lengthen. If it expires the state becomes `StopFailed`
    /// and this returns (the Job Object kills the rest when ORION exits).
    /// The deadline may be shorter than a start in progress (`START_DEADLINE`):
    /// that is deliberate and fails closed. The state is `StopFailed`, so the
    /// late start finishes in `run_start`, which kills the newcomer and never
    /// hands it out; anything left is removed by the Job Object (kill-on-close).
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
        // No automatic replacement: the call ends at once with `Blocked`
        // while the detached stop is still running.
        let r = within(lc.acquire(&start, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::Blocked(_))), "{:?}", r.err());
        within(fake.stop_started.notified()).await;
        fake.release.notify_one(); // fails: `confirmed` is false
        within(lc.shutdown()).await; // waits for the detached stop to finish
        assert!(lc.is_failed());
        let r = within(lc.acquire(&start, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::StopUnconfirmed(_))));
        assert_eq!(starts.load(Ordering::SeqCst), 0, "no arrancó nada");
    }

    /// A call that had to wait for a stop it did not begin never starts a
    /// server afterwards: it fails and the caller may retry.
    #[tokio::test(start_paused = true)]
    async fn a_call_that_waited_for_someone_elses_stop_does_not_start_a_server() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        fake.confirmed.store(true, Ordering::SeqCst);
        lc.install(fake.clone());
        lc.request_stop();
        within(fake.stop_started.notified()).await;
        let starts = Arc::new(AtomicUsize::new(0));
        let counter = starts.clone();
        let start = move || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            counter.fetch_add(1, Ordering::SeqCst);
            not_installed()
        };
        let waiter = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.acquire(start, unhealthy).await.err() })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.release.notify_one();
        let r = within(waiter).await;
        assert!(matches!(r, Ok(Some(ProviderError::Blocked(_)))), "{r:?}");
        assert_eq!(starts.load(Ordering::SeqCst), 0, "no arrancó nada");
        assert!(lc.is_idle());
    }

    /// A failed health check stops the server and ends that call with
    /// `Blocked`; it never starts a replacement. Only a NEW call that finds
    /// `Idle` starts one.
    #[tokio::test(start_paused = true)]
    async fn a_failed_health_never_starts_a_replacement() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        fake.confirmed.store(true, Ordering::SeqCst);
        fake.release.notify_one(); // its stop finishes at once
        lc.install(fake.clone());
        let starts = Arc::new(AtomicUsize::new(0));
        let counter = starts.clone();
        let start = move || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            counter.fetch_add(1, Ordering::SeqCst);
            not_installed()
        };
        let r = within(lc.acquire(&start, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::Blocked(_))), "{:?}", r.err());
        // The stop is confirmed: the state returns to Idle, nothing started.
        within(async {
            while !lc.is_idle() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert_eq!(starts.load(Ordering::SeqCst), 0, "no arrancó nada");
        assert_eq!(fake.stops.load(Ordering::SeqCst), 1);
        // A new call finds Idle on its first look and starts.
        let r = within(lc.acquire(&start, unhealthy)).await;
        assert!(
            matches!(r, Err(ProviderError::NotInstalled(_))),
            "{:?}",
            r.err()
        );
        assert_eq!(starts.load(Ordering::SeqCst), 1);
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
        assert!(
            matches!(sent, Ok(Some(ProviderError::Blocked(_)))),
            "{sent:?}"
        );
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

    /// A health check that is slow while a stop begins: the server it vouched
    /// for is never handed out.
    async fn slow_health_then_stop(confirmed: bool) -> (ProviderResult<Arc<Fake>>, usize) {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        fake.confirmed.store(confirmed, Ordering::SeqCst);
        fake.release.notify_one(); // its stop finishes at once
        lc.install(fake.clone());
        let gate = Arc::new(Notify::new());
        let starts = Arc::new(AtomicUsize::new(0));
        let (g, n) = (gate.clone(), starts.clone());
        let acquirer = {
            let lc = lc.clone();
            tokio::spawn(async move {
                lc.acquire(
                    move || {
                        n.fetch_add(1, Ordering::SeqCst);
                        not_installed()
                    },
                    move |_| {
                        let g = g.clone();
                        Box::pin(async move {
                            g.notified().await;
                            true
                        })
                    },
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await; // inside the health check
        lc.request_stop();
        tokio::time::sleep(Duration::from_millis(10)).await; // the stop is over
        gate.notify_one(); // the health check answers "healthy"
        let r = within(acquirer).await.unwrap_or_else(|_| panic!("tarea"));
        (r, starts.load(Ordering::SeqCst))
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_during_the_health_check_is_never_handed_out() {
        // Stop confirmed: the stopped server is not returned and this call does
        // not start another one either (it did not begin the stop).
        let (r, starts) = slow_health_then_stop(true).await;
        assert!(matches!(r, Err(ProviderError::Blocked(_))), "{:?}", r.err());
        assert_eq!(starts, 0);
        // Stop not confirmed: nothing is returned and nothing is started.
        let (r, starts) = slow_health_then_stop(false).await;
        assert!(
            matches!(r, Err(ProviderError::StopUnconfirmed(_))),
            "{:?}",
            r.err()
        );
        assert_eq!(starts, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn is_current_follows_the_state() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let fake = Arc::new(Fake::default());
        lc.install(fake.clone());
        assert!(lc.is_current(&fake));
        assert!(!lc.is_current(&Arc::new(Fake::default())));
        lc.request_stop();
        assert!(!lc.is_current(&fake));
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_that_panics_synchronously_fails_closed() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        let start = || -> BoxFuture<'static, Result<Arc<Fake>, StartError>> {
            panic!("fallo al construir el arranque")
        };
        let handle = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.acquire(start, unhealthy).await.err() })
        };
        assert!(
            within(handle).await.is_err(),
            "la tarea debía entrar en pánico"
        );
        assert!(lc.is_failed());
        let r = within(lc.acquire(not_installed, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::StopUnconfirmed(_))));
    }

    fn hanging_start(
        lc: &Arc<Lifecycle<Fake>>,
        spawned: bool,
    ) -> impl Fn() -> BoxFuture<'static, Result<Arc<Fake>, StartError>> + use<> {
        let lc = lc.clone();
        move || {
            let lc = lc.clone();
            Box::pin(async move {
                if spawned {
                    lc.note_spawned();
                }
                std::future::pending::<Result<Arc<Fake>, StartError>>().await
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_start_hits_its_deadline() {
        // A process was spawned and never confirmed dead: StopFailed.
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        lc.set_start_deadline(Duration::from_secs(1));
        let r = within(lc.acquire(hanging_start(&lc, true), unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::StopUnconfirmed(_))));
        assert!(lc.is_failed());
        // Nothing was spawned: back to Idle, a later start is possible.
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        lc.set_start_deadline(Duration::from_secs(1));
        let r = within(lc.acquire(hanging_start(&lc, false), unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::Protocol(_))));
        assert!(!lc.is_failed());
        let r = within(lc.acquire(not_installed, unhealthy)).await;
        assert!(matches!(r, Err(ProviderError::NotInstalled(_))));
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_returns_in_time_while_a_start_hangs() {
        let lc = Lifecycle::<Fake>::new("el servidor de prueba");
        lc.set_deadlines(Duration::from_secs(5), Duration::from_secs(5));
        lc.set_start_deadline(Duration::from_secs(60));
        let start = hanging_start(&lc, true);
        let acquirer = {
            let lc = lc.clone();
            tokio::spawn(async move { lc.acquire(start, unhealthy).await.err() })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let begun = tokio::time::Instant::now();
        within(lc.shutdown()).await;
        assert!(begun.elapsed() <= Duration::from_secs(6));
        assert!(lc.is_failed(), "arranque colgado: no se da por parado");
        // The hung start still ends on its own deadline and records nothing new.
        tokio::time::sleep(Duration::from_secs(61)).await;
        assert!(matches!(
            within(acquirer).await,
            Ok(Some(ProviderError::StopUnconfirmed(_)))
        ));
        assert!(lc.is_failed());
    }
}
