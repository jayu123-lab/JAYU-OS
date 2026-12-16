//! Google Gemini through the Antigravity CLI `agy`.
//!
//! NO PROBADO con agy real: la CLI no está instalada en este equipo (y ORION no
//! la instala). Todo lo de abajo sigue la descripción del encargo
//! (`agy login --status`, `agy login`, `agy logout`,
//! `agy -p <prompt> --output-format stream-json --sandbox`, eventos
//! `init` / `step_update` / `result`). El análisis de eventos es tolerante:
//! si el formato real difiere, la respuesta falla con un error claro en vez de
//! inventar texto.
//!
//! Reglas:
//! - nunca `--dangerously-skip-permissions`; siempre `--sandbox`;
//! - el coste no se puede verificar por API: los modelos son `Unknown` salvo
//!   que el usuario declare `gemini_plan_declared_free = true`, y entonces son
//!   `PlanIncluded` con la evidencia "declarado por el usuario, no verificado";
//! - la ruta de clave de Gemini API NO está implementada (bloqueada en esta fase).

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::procs;
use crate::provider::{
    AuthState, ChatMessage, ChatOutcome, ChatRequest, ConnectFlow, CostClass, ModelInfo,
    ProviderAdapter, ProviderError, ProviderId, ProviderResult, ProviderStatus, QuotaInfo,
    StreamEvent, Usage, UsageSource,
};
use crate::redact::redact;

pub const INSTALL_HINT: &str = "https://antigravity.google/docs/install/";
/// Longest prompt passed as a command-line argument.
pub const MAX_PROMPT_CHARS: usize = 24_000;
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
const SEND_TIMEOUT: Duration = Duration::from_secs(300);
const API_KEY_BLOCKED: &str = "La clave de Gemini API está bloqueada en esta fase: su nivel \
                               gratuito no se puede verificar por API";

/// Settings the app passes in (read from its own config file).
#[derive(Clone, Debug)]
pub struct GeminiConfig {
    /// `gemini_plan_declared_free`: the user says their Gemini plan is free.
    pub plan_declared_free: bool,
    /// Fixed model list `(id, display name)`. An id of `default` means "do not
    /// pass `--model`" (agy picks its own default).
    pub models: Vec<(String, String)>,
    /// Empty folder owned by ORION used as the working directory.
    pub workdir: PathBuf,
    /// Explicit path to `agy` (tests, custom installs).
    pub exe_override: Option<PathBuf>,
}

impl GeminiConfig {
    #[must_use]
    pub fn new(workdir: PathBuf, plan_declared_free: bool) -> Self {
        Self {
            plan_declared_free,
            models: vec![(
                "default".to_owned(),
                "Modelo por defecto de Antigravity".to_owned(),
            )],
            workdir,
            exe_override: None,
        }
    }
}

// ------------------------------------------------------------ pure helpers

/// `AuthState` to show if someone tries the Gemini API key route.
#[must_use]
pub fn api_key_route_state() -> AuthState {
    AuthState::Blocked {
        reason: API_KEY_BLOCKED.into(),
    }
}

#[must_use]
pub fn models_for(config: &GeminiConfig) -> Vec<ModelInfo> {
    let (cost, evidence) = if config.plan_declared_free {
        (
            CostClass::PlanIncluded,
            "declarado por el usuario, no verificado (lista de modelos fija de ORION)",
        )
    } else {
        (
            CostClass::Unknown,
            "el coste de Gemini no se puede verificar por API (lista de modelos fija de ORION)",
        )
    };
    config
        .models
        .iter()
        .enumerate()
        .map(|(i, (id, name))| ModelInfo {
            id: id.clone(),
            display_name: name.clone(),
            cost,
            cost_evidence: evidence.to_owned(),
            is_default: i == 0,
        })
        .collect()
}

/// Builds the single prompt string passed with `-p`. Never starts with `-`.
#[must_use]
pub fn build_prompt(request: &ChatRequest) -> String {
    let mut p = String::from("[ORION] ");
    p.push_str(&request.instructions);
    if !request.context.trim().is_empty() {
        p.push_str("\n\n");
        p.push_str(&request.context);
    }
    p.push_str("\n\nResponde solo con texto. No uses herramientas ni modifiques archivos.\n\n");
    let msgs = &request.messages;
    let single_user = matches!(msgs.as_slice(), [ChatMessage { role, .. }] if role == "user");
    for m in msgs {
        if single_user {
            p.push_str(&m.content);
        } else {
            let who = match m.role.as_str() {
                "assistant" => "Asistente",
                "system" => "Sistema",
                _ => "Usuario",
            };
            p.push_str(&format!("{who}: {}\n\n", m.content));
        }
    }
    p
}

/// Arguments for a send. `Err` when the prompt is too long.
///
/// # Errors
/// `Blocked` when the prompt exceeds `MAX_PROMPT_CHARS`.
pub fn build_send_args(request: &ChatRequest) -> ProviderResult<Vec<String>> {
    let prompt = build_prompt(request);
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(ProviderError::Blocked(format!(
            "El mensaje con su contexto supera {MAX_PROMPT_CHARS} caracteres, el máximo para \
             enviarlo a agy como argumento. Acorta el texto o quita contexto."
        )));
    }
    let mut args = vec![
        "-p".to_owned(),
        prompt,
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--sandbox".to_owned(),
    ];
    if request.model != "default" && !request.model.is_empty() {
        args.push("--model".to_owned());
        args.push(request.model.clone());
    }
    Ok(args)
}

/// One parsed line of `--output-format stream-json`.
#[derive(Debug)]
pub enum AgyEvent {
    Init,
    /// Text produced by a step. May be a delta or the full text so far.
    Text(String),
    Result {
        text: Option<String>,
        usage: Option<Usage>,
        error: Option<String>,
    },
    Other,
}

fn first_string<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str))
}

#[must_use]
pub fn parse_agy_line(line: &str) -> Option<AgyEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    Some(match kind {
        "init" => AgyEvent::Init,
        "step_update" => {
            // Look for text in the event and in a nested `step`.
            let text = first_string(&v, &["text", "delta", "content"]).or_else(|| {
                v.get("step")
                    .and_then(|s| first_string(s, &["text", "delta", "content"]))
            });
            match text {
                Some(t) if !t.is_empty() => AgyEvent::Text(t.to_owned()),
                _ => AgyEvent::Other,
            }
        }
        "result" => {
            let u = v.get("usage").filter(|u| u.is_object());
            let usage = u.map(|u| Usage {
                input_tokens: u
                    .get("input_tokens")
                    .or_else(|| u.get("inputTokens"))
                    .or_else(|| u.get("prompt_tokens"))
                    .and_then(Value::as_u64),
                output_tokens: u
                    .get("output_tokens")
                    .or_else(|| u.get("outputTokens"))
                    .or_else(|| u.get("completion_tokens"))
                    .and_then(Value::as_u64),
                source: UsageSource::Official,
            });
            let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                || v.get("subtype")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.contains("error"));
            let error = if is_error {
                Some(
                    first_string(&v, &["error", "message", "result"])
                        .unwrap_or("agy informó un error")
                        .to_owned(),
                )
            } else {
                v.get("error").and_then(Value::as_str).map(str::to_owned)
            };
            AgyEvent::Result {
                text: first_string(&v, &["result", "text", "response", "content"])
                    .map(str::to_owned),
                usage,
                error,
            }
        }
        _ => AgyEvent::Other,
    })
}

/// Joins step texts that may be deltas or cumulative snapshots.
fn merge_text(acc: &mut String, incoming: &str) -> String {
    if !acc.is_empty() && incoming.starts_with(acc.as_str()) {
        let tail = incoming[acc.len()..].to_owned();
        incoming.clone_into(acc);
        tail
    } else {
        acc.push_str(incoming);
        incoming.to_owned()
    }
}

/// Classifies agy's login-status command output.
#[must_use]
pub fn auth_from_status(success: bool, stdout: &str, stderr: &str) -> AuthState {
    let text = format!("{stdout}\n{stderr}").to_lowercase();
    let negative = [
        "not logged in",
        "not signed in",
        "logged out",
        "no active",
        "not authenticated",
        "unauthenticated",
    ]
    .iter()
    .any(|n| text.contains(n));
    if success && !negative {
        AuthState::Connected {
            account: None,
            plan: None,
        }
    } else if text.contains("expired") {
        AuthState::Expired
    } else {
        AuthState::NotConnected
    }
}

#[must_use]
pub fn map_agy_error(text: &str) -> ProviderError {
    let lower = text.to_lowercase();
    let has = |n: &[&str]| n.iter().any(|x| lower.contains(x));
    if has(&[
        "not logged in",
        "login required",
        "please log in",
        "not authenticated",
    ]) {
        ProviderError::NotConnected
    } else if has(&["expired", "401", "unauthorized"]) {
        ProviderError::AuthExpired
    } else if has(&["quota", "rate limit", "429", "resource exhausted"]) {
        ProviderError::QuotaExhausted(redact(text))
    } else if has(&[
        "network",
        "dns",
        "timed out",
        "connection refused",
        "offline",
    ]) {
        ProviderError::Offline
    } else {
        ProviderError::Protocol(redact(text))
    }
}

/// Windows batch shims cannot receive arbitrary text safely.
fn is_batch_shim(p: &std::path::Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

// ---------------------------------------------------------------- adapter

/// Gemini via `agy`. NO PROBADO con agy real.
pub struct GeminiAdapter {
    config: GeminiConfig,
    /// Cancelled by `shutdown` to stop any running `agy` process.
    stop: Arc<StdMutex<CancellationToken>>,
}

impl GeminiAdapter {
    #[must_use]
    pub fn new(config: GeminiConfig) -> Self {
        Self {
            config,
            stop: Arc::new(StdMutex::new(CancellationToken::new())),
        }
    }

    fn exe(&self) -> Option<PathBuf> {
        if let Some(p) = &self.config.exe_override {
            return p.is_file().then(|| p.clone());
        }
        let mut extra = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            extra.push(local.join("Programs").join("Antigravity").join("bin"));
            extra.push(local.join("Programs").join("agy"));
            extra.push(local.join("agy").join("bin"));
        }
        procs::find_executable(&["agy"], &extra)
    }

    fn command(&self, exe: &std::path::Path, args: &[String]) -> Command {
        let mut cmd = Command::new(exe);
        cmd.args(args).current_dir(&self.config.workdir);
        cmd
    }

    fn stop_token(&self) -> CancellationToken {
        self.stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .child_token()
    }
}

#[async_trait]
impl ProviderAdapter for GeminiAdapter {
    fn id(&self) -> ProviderId {
        ProviderId::GoogleGemini
    }

    async fn status(&self) -> ProviderStatus {
        let Some(exe) = self.exe() else {
            return ProviderStatus {
                provider: self.id(),
                auth: AuthState::NotInstalled {
                    hint: INSTALL_HINT.into(),
                },
                detail: None,
            };
        };
        let cmd = self.command(&exe, &["login".to_owned(), "--status".to_owned()]);
        let auth = match procs::run_capture(cmd, STATUS_TIMEOUT).await {
            Some(out) => auth_from_status(out.success, &out.stdout, &out.stderr),
            None => AuthState::Unknown {
                reason: "agy no respondió a `agy login --status`".into(),
            },
        };
        ProviderStatus {
            provider: self.id(),
            auth,
            detail: Some("Antigravity CLI (no probado)".into()),
        }
    }

    async fn connect(&self) -> ProviderResult<ConnectFlow> {
        let exe = self
            .exe()
            .ok_or_else(|| ProviderError::NotInstalled(INSTALL_HINT.into()))?;
        // The official login opens the browser itself; give it a visible console.
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("login").current_dir(&self.config.workdir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
            cmd.creation_flags(CREATE_NEW_CONSOLE);
        }
        cmd.spawn()
            .map_err(|e| ProviderError::Protocol(format!("no se pudo iniciar `agy login`: {e}")))?;
        Ok(ConnectFlow::BrowserOpened { url: None })
    }

    async fn disconnect(&self) -> ProviderResult<()> {
        let exe = self
            .exe()
            .ok_or_else(|| ProviderError::NotInstalled(INSTALL_HINT.into()))?;
        let cmd = self.command(&exe, &["logout".to_owned()]);
        match procs::run_capture(cmd, STATUS_TIMEOUT).await {
            Some(out) if out.success => Ok(()),
            Some(out) => Err(map_agy_error(&format!("{}{}", out.stdout, out.stderr))),
            None => Err(ProviderError::Protocol("`agy logout` no respondió".into())),
        }
    }

    async fn models(&self) -> ProviderResult<Vec<ModelInfo>> {
        if self.exe().is_none() {
            return Err(ProviderError::NotInstalled(INSTALL_HINT.into()));
        }
        Ok(models_for(&self.config))
    }

    async fn quota(&self) -> QuotaInfo {
        QuotaInfo::unknown()
    }

    async fn send(
        &self,
        request: ChatRequest,
        events: mpsc::Sender<StreamEvent>,
        cancel: CancellationToken,
    ) -> ProviderResult<ChatOutcome> {
        let exe = self
            .exe()
            .ok_or_else(|| ProviderError::NotInstalled(INSTALL_HINT.into()))?;
        if is_batch_shim(&exe) {
            return Err(ProviderError::Blocked(
                "agy es un script .cmd/.bat: no se le puede pasar texto de forma segura. \
                 Instala la versión .exe."
                    .into(),
            ));
        }
        let args = build_send_args(&request)?;
        let mut child = procs::spawn_managed(self.command(&exe, &args))
            .map_err(|e| ProviderError::Protocol(format!("no se pudo iniciar agy: {e}")))?;
        drop(child.take_stdin());
        let (Some(stdout), Some(mut stderr)) = (child.take_stdout(), child.take_stderr()) else {
            child.kill().await;
            return Err(ProviderError::Protocol("agy sin salida".into()));
        };
        let err_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = (&mut stderr).take(8_192).read_to_end(&mut buf).await;
            // Keep draining so the pipe never blocks the child.
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            String::from_utf8_lossy(&buf).into_owned()
        });

        let stop = self.stop_token();
        let mut lines = BufReader::new(stdout).lines();
        let mut text = String::new();
        let mut usage: Option<Usage> = None;
        let mut final_text: Option<String> = None;
        let mut failure: Option<String> = None;
        let deadline = tokio::time::sleep(SEND_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            let line = tokio::select! {
                () = cancel.cancelled() => { child.kill().await; return Err(ProviderError::Cancelled); }
                () = stop.cancelled() => { child.kill().await; return Err(ProviderError::Cancelled); }
                () = &mut deadline => {
                    child.kill().await;
                    return Err(ProviderError::Incomplete("agy tardó demasiado en responder".into()));
                }
                l = lines.next_line() => l,
            };
            let Ok(Some(line)) = line else { break };
            match parse_agy_line(&line) {
                Some(AgyEvent::Text(t)) => {
                    let delta = merge_text(&mut text, &t);
                    if !delta.is_empty() {
                        let _ = events.send(StreamEvent::Delta { text: delta }).await;
                    }
                }
                Some(AgyEvent::Result {
                    text: t,
                    usage: u,
                    error,
                }) => {
                    final_text = t;
                    usage = u.or(usage);
                    failure = error;
                }
                _ => {}
            }
        }
        let status = child.wait().await.ok();
        let stderr_text = err_task.await.unwrap_or_default();
        if let Some(e) = failure {
            return Err(map_agy_error(&e));
        }
        if status.is_some_and(|s| !s.success()) && final_text.is_none() && text.is_empty() {
            return Err(map_agy_error(&stderr_text));
        }
        let answer = final_text.filter(|t| !t.is_empty()).unwrap_or(text.clone());
        if answer.is_empty() {
            return Err(ProviderError::Incomplete(
                "agy terminó sin devolver texto (formato de salida no reconocido)".into(),
            ));
        }
        if answer != text {
            let tail = answer.strip_prefix(text.as_str()).unwrap_or(&answer);
            let _ = events
                .send(StreamEvent::Delta {
                    text: tail.to_owned(),
                })
                .await;
        }
        if let Some(u) = usage.clone() {
            let _ = events.send(StreamEvent::Usage(u)).await;
        }
        let _ = events.send(StreamEvent::Done).await;
        Ok(ChatOutcome {
            model: request.model,
            text: answer,
            usage,
        })
    }

    async fn shutdown(&self) {
        let mut guard = self
            .stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.cancel();
        *guard = CancellationToken::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(content: &str) -> ChatRequest {
        ChatRequest {
            model: "default".into(),
            instructions: "Eres ORION.".into(),
            context: String::new(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: content.into(),
            }],
            max_output_tokens: None,
        }
    }

    #[test]
    fn args_are_sandboxed_and_never_skip_permissions() {
        let Ok(args) = build_send_args(&req("hola")) else {
            panic!("args")
        };
        assert_eq!(args[0], "-p");
        assert!(args.contains(&"--sandbox".to_owned()));
        assert!(args.contains(&"stream-json".to_owned()));
        assert!(!args.iter().any(|a| a.contains("dangerously")));
        assert!(
            !args.contains(&"--model".to_owned()),
            "default no pasa --model"
        );
        assert!(!args[1].starts_with('-'));
        let mut r = req("hola");
        r.model = "gemini-x".into();
        let Ok(args) = build_send_args(&r) else {
            panic!("args")
        };
        assert!(args.windows(2).any(|w| w == ["--model", "gemini-x"]));
    }

    #[test]
    fn long_prompt_is_blocked() {
        let big = "a".repeat(MAX_PROMPT_CHARS + 1);
        assert!(matches!(
            build_send_args(&req(&big)),
            Err(ProviderError::Blocked(_))
        ));
        let ok = "a".repeat(1_000);
        assert!(build_send_args(&req(&ok)).is_ok());
    }

    #[test]
    fn parses_stream_json_events() {
        assert!(matches!(
            parse_agy_line(r#"{"type":"init","session_id":"s"}"#),
            Some(AgyEvent::Init)
        ));
        assert!(matches!(
            parse_agy_line(r#"{"type":"step_update","text":"Hola"}"#),
            Some(AgyEvent::Text(t)) if t == "Hola"
        ));
        assert!(matches!(
            parse_agy_line(r#"{"type":"step_update","step":{"delta":"x"}}"#),
            Some(AgyEvent::Text(t)) if t == "x"
        ));
        assert!(parse_agy_line("no es json").is_none());
        let Some(AgyEvent::Result { text, usage, error }) = parse_agy_line(
            r#"{"type":"result","result":"Hola mundo","usage":{"input_tokens":7,"output_tokens":3}}"#,
        ) else {
            panic!("result");
        };
        assert_eq!(text.as_deref(), Some("Hola mundo"));
        assert_eq!(error, None);
        let u = usage.unwrap_or(Usage {
            input_tokens: None,
            output_tokens: None,
            source: UsageSource::Unknown,
        });
        assert_eq!(
            (u.input_tokens, u.output_tokens, u.source),
            (Some(7), Some(3), UsageSource::Official)
        );
        let Some(AgyEvent::Result { error, .. }) =
            parse_agy_line(r#"{"type":"result","is_error":true,"result":"quota exceeded"}"#)
        else {
            panic!("result");
        };
        assert_eq!(error.as_deref(), Some("quota exceeded"));
    }

    #[test]
    fn merge_handles_delta_and_cumulative() {
        let mut acc = String::new();
        assert_eq!(merge_text(&mut acc, "Ho"), "Ho");
        assert_eq!(merge_text(&mut acc, "la"), "la");
        assert_eq!(acc, "Hola");
        let mut acc2 = String::new();
        merge_text(&mut acc2, "Ho");
        assert_eq!(merge_text(&mut acc2, "Hola"), "la");
        assert_eq!(acc2, "Hola");
    }

    #[test]
    fn cost_is_unknown_unless_user_declares_free() {
        let cfg = GeminiConfig::new(std::env::temp_dir(), false);
        let m = models_for(&cfg);
        assert_eq!(m[0].cost, CostClass::Unknown);
        let cfg = GeminiConfig::new(std::env::temp_dir(), true);
        let m = models_for(&cfg);
        assert_eq!(m[0].cost, CostClass::PlanIncluded);
        assert!(
            m[0].cost_evidence
                .contains("declarado por el usuario, no verificado")
        );
    }

    #[test]
    fn status_and_errors() {
        assert!(matches!(
            auth_from_status(true, "Logged in as x", ""),
            AuthState::Connected { .. }
        ));
        assert_eq!(
            auth_from_status(true, "Not logged in", ""),
            AuthState::NotConnected
        );
        assert_eq!(
            auth_from_status(false, "", "session expired"),
            AuthState::Expired
        );
        assert_eq!(auth_from_status(false, "", ""), AuthState::NotConnected);
        assert!(matches!(
            map_agy_error("429 quota"),
            ProviderError::QuotaExhausted(_)
        ));
        assert_eq!(map_agy_error("Please log in"), ProviderError::NotConnected);
        assert!(
            matches!(api_key_route_state(), AuthState::Blocked { reason } if reason.contains("bloqueada en esta fase"))
        );
    }

    #[test]
    fn missing_agy_is_not_installed() {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            let mut cfg = GeminiConfig::new(std::env::temp_dir(), false);
            cfg.exe_override = Some(PathBuf::from("Z:\\no\\existe\\agy.exe"));
            let a = GeminiAdapter::new(cfg);
            let s = a.status().await;
            assert!(matches!(&s.auth, AuthState::NotInstalled { hint } if hint == INSTALL_HINT));
            assert!(matches!(
                a.models().await,
                Err(ProviderError::NotInstalled(_))
            ));
        });
    }
}
