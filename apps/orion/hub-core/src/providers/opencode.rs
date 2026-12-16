//! OpenCode adapter: runs `opencode serve` on 127.0.0.1 and talks to its
//! stable HTTP API (no `/api/*`).
//!
//! Verified against OpenCode 1.18.31: the OpenAPI spec of the installed binary,
//! the stdout line `opencode server listening on http://127.0.0.1:PORT`, the
//! HTTP basic auth (user `opencode`, password from `OPENCODE_SERVER_PASSWORD`,
//! 401 without it) and the shape of `/config/providers` and `/event`.
//! The real message flow (`POST /session/{id}/message`) is NOT PROBADO because
//! it can consume provider quota.
//!
//! Safety rules enforced here:
//! - server only on loopback, protected by a random per-run password;
//! - sessions are created with a ruleset that denies every permission, every
//!   tool is disabled in the prompt, and any permission/question request is
//!   answered with a rejection and aborts the turn (`Blocked`);
//! - only `Free` models (OpenCode reports cost 0) are usable. Anthropic,
//!   Ollama, GitHub Copilot and NVIDIA providers and every Claude model are
//!   excluded. OpenAI models are never `PlanIncluded` because ORION cannot
//!   verify that the ChatGPT login (and not an API key) is the one in use
//!   without reading OpenCode's credential files, which it must not do.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use rand::RngCore;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::procs::{self, IDLE_TIMEOUT, IdleTimer, ManagedChild, SseParser};
use crate::provider::{
    AuthState, ChatOutcome, ChatRequest, ConnectFlow, CostClass, ModelInfo, ProviderAdapter,
    ProviderError, ProviderId, ProviderResult, ProviderStatus, QuotaInfo, StreamEvent, Usage,
    UsageSource,
};
use crate::redact::redact;

const INSTALL_HINT: &str = "https://opencode.ai/docs/";
const START_TIMEOUT: Duration = Duration::from_secs(25);
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const LOGIN_INSTRUCTIONS: &str = "Abre una terminal y ejecuta `opencode auth login`; elige un \
    proveedor gratuito y termina el inicio de sesión. Después vuelve aquí y pulsa Actualizar.";

/// Tools OpenCode may offer; all are switched off in every prompt. The live
/// list from `/experimental/tool/ids` is merged in when available.
const KNOWN_TOOLS: &[&str] = &[
    "bash",
    "edit",
    "write",
    "read",
    "grep",
    "glob",
    "list",
    "patch",
    "apply_patch",
    "multiedit",
    "webfetch",
    "websearch",
    "codesearch",
    "todowrite",
    "todoread",
    "task",
    "skill",
    "lsp",
    "question",
    "batch",
];

// ------------------------------------------------------------ pure helpers

/// Providers ORION never uses through OpenCode.
#[must_use]
pub fn is_excluded_provider(provider_id: &str) -> bool {
    let id = provider_id.to_ascii_lowercase();
    ["anthropic", "ollama", "github-copilot", "copilot", "nvidia"]
        .iter()
        .any(|p| id == *p || id.starts_with(&format!("{p}-")) || id.starts_with(&format!("{p}/")))
        || id.contains("claude")
}

fn mentions_claude(model: &Value) -> bool {
    ["id", "name", "family"]
        .iter()
        .filter_map(|k| model.get(*k).and_then(Value::as_str))
        .any(|s| s.to_ascii_lowercase().contains("claude"))
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// True only if every price OpenCode reports for the model is exactly zero and
/// both input and output prices are present.
#[must_use]
pub fn model_is_zero_cost(model: &Value) -> bool {
    let Some(cost) = model.get("cost").filter(|c| c.is_object()) else {
        return false;
    };
    let zero_pair =
        |c: &Value| num(c.get("input")) == Some(0.0) && num(c.get("output")) == Some(0.0);
    if !zero_pair(cost) {
        return false;
    }
    if let Some(tiers) = cost.get("tiers").and_then(Value::as_array)
        && !tiers.iter().all(zero_pair)
    {
        return false;
    }
    if let Some(over) = cost.get("experimentalOver200K").filter(|c| c.is_object())
        && !zero_pair(over)
    {
        return false;
    }
    true
}

/// Classifies one model, or `None` when the provider/model is excluded.
///
/// `openai_oauth_verified` is always `false` today: see the module docs.
#[must_use]
pub fn classify_model(
    provider_id: &str,
    model: &Value,
    openai_oauth_verified: bool,
) -> Option<ModelInfo> {
    if is_excluded_provider(provider_id) || mentions_claude(model) {
        return None;
    }
    let raw_id = model.get("id").and_then(Value::as_str)?;
    let name = model.get("name").and_then(Value::as_str).unwrap_or(raw_id);
    let zero = model_is_zero_cost(model);
    let (cost, evidence) = if provider_id.eq_ignore_ascii_case("openai") {
        if !zero {
            (
                CostClass::Paid,
                "OpenCode informa un precio mayor que 0 para este modelo de OpenAI".to_owned(),
            )
        } else if openai_oauth_verified {
            (
                CostClass::PlanIncluded,
                "OpenAI con inicio de sesión de ChatGPT; comparte cuota con GPT/Codex".to_owned(),
            )
        } else {
            (
                CostClass::Unknown,
                "precio 0 informado, pero no se puede verificar que sea el plan de ChatGPT \
                 (comparte cuota con GPT/Codex)"
                    .to_owned(),
            )
        }
    } else if zero {
        (
            CostClass::Free,
            "OpenCode informa cost.input=0 y cost.output=0 (sin tramos de pago)".to_owned(),
        )
    } else if model.get("cost").is_some_and(Value::is_object) {
        (
            CostClass::Paid,
            "OpenCode informa un precio mayor que 0".to_owned(),
        )
    } else {
        (
            CostClass::Unknown,
            "OpenCode no informa el precio".to_owned(),
        )
    };
    Some(ModelInfo {
        id: format!("{provider_id}/{raw_id}"),
        display_name: format!("{name} (OpenCode · {provider_id})"),
        cost,
        cost_evidence: evidence,
        is_default: false,
    })
}

/// Models from `/config/providers`, usable ones first.
#[must_use]
pub fn models_from_providers(result: &Value, defaults: &HashMap<String, String>) -> Vec<ModelInfo> {
    let mut out = Vec::new();
    let Some(providers) = result.get("providers").and_then(Value::as_array) else {
        return out;
    };
    for p in providers {
        let Some(pid) = p.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(models) = p.get("models").and_then(Value::as_object) else {
            continue;
        };
        for m in models.values() {
            if let Some(mut info) = classify_model(pid, m, false) {
                let raw = info.id.rsplit_once('/').map_or("", |(_, r)| r).to_owned();
                info.is_default =
                    info.cost == CostClass::Free && defaults.get(pid).is_some_and(|d| *d == raw);
                out.push(info);
            }
        }
    }
    out.sort_by_key(|m| match m.cost {
        CostClass::Free | CostClass::PlanIncluded => 0,
        CostClass::Unknown => 1,
        CostClass::Paid => 2,
    });
    out
}

/// Splits `provider/model` (the model id may itself contain slashes).
#[must_use]
pub fn split_model_id(id: &str) -> Option<(&str, &str)> {
    let (p, m) = id.split_once('/')?;
    (!p.is_empty() && !m.is_empty()).then_some((p, m))
}

/// Extracts the base URL from the server's startup line.
#[must_use]
pub fn parse_listen_line(line: &str) -> Option<String> {
    let rest = line.split("listening on ").nth(1)?.trim();
    let url = rest.split_whitespace().next()?;
    let tail = url.strip_prefix("http://127.0.0.1:")?;
    let port: u16 = tail.trim_end_matches('/').parse().ok()?;
    Some(format!("http://127.0.0.1:{port}"))
}

/// Deny-everything ruleset for the session.
#[must_use]
pub fn deny_all_ruleset() -> Value {
    json!([{ "permission": "*", "pattern": "*", "action": "deny" }])
}

#[must_use]
pub fn build_session_body() -> Value {
    json!({ "title": "ORION", "permission": deny_all_ruleset() })
}

#[must_use]
pub fn build_message_body(request: &ChatRequest, tool_names: &[String]) -> Option<Value> {
    let (provider, model) = split_model_id(&request.model)?;
    let mut tools = serde_json::Map::new();
    for t in KNOWN_TOOLS {
        tools.insert((*t).to_owned(), Value::Bool(false));
    }
    for t in tool_names {
        tools.insert(t.clone(), Value::Bool(false));
    }
    let mut system = request.instructions.clone();
    if !request.context.trim().is_empty() {
        system.push_str("\n\n");
        system.push_str(&request.context);
    }
    system.push_str("\n\nResponde solo con texto. No tienes herramientas ni permisos.");
    let prompt = request
        .messages
        .iter()
        .map(|m| match m.role.as_str() {
            "assistant" => format!("Asistente: {}", m.content),
            "system" => format!("Sistema: {}", m.content),
            _ if request.messages.len() == 1 => m.content.clone(),
            _ => format!("Usuario: {}", m.content),
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    Some(json!({
        "model": { "providerID": provider, "modelID": model },
        "system": system,
        "tools": Value::Object(tools),
        "parts": [{ "type": "text", "text": prompt }],
    }))
}

/// Maps an OpenCode message/session error object.
#[must_use]
pub fn map_opencode_error(err: &Value) -> ProviderError {
    let name = err.get("name").and_then(Value::as_str).unwrap_or("");
    let data = err.get("data").unwrap_or(&Value::Null);
    let message = data.get("message").and_then(Value::as_str).unwrap_or("");
    let status = data.get("statusCode").and_then(Value::as_u64).unwrap_or(0);
    match name {
        "ProviderAuthError" => ProviderError::AuthExpired,
        "MessageAbortedError" => ProviderError::Cancelled,
        "APIError" if status == 401 || status == 403 => ProviderError::AuthExpired,
        "APIError" if status == 429 => ProviderError::QuotaExhausted(redact(message)),
        "APIError" if status >= 400 => ProviderError::Http {
            status: u16::try_from(status).unwrap_or(500),
            message: redact(message),
        },
        _ => {
            let lower = message.to_lowercase();
            if lower.contains("quota") || lower.contains("rate limit") {
                ProviderError::QuotaExhausted(redact(message))
            } else if lower.contains("network")
                || lower.contains("econnrefused")
                || lower.contains("fetch failed")
            {
                ProviderError::Offline
            } else {
                ProviderError::Protocol(redact(message))
            }
        }
    }
}

/// What to do after one SSE event.
#[derive(Debug, PartialEq)]
pub enum OcStep {
    Continue,
    Delta(String),
    /// Reject this permission request (id) and abort the turn.
    RejectPermission(String),
    /// Reject this question request (id) and abort the turn.
    RejectQuestion(String),
    /// A tool ran or started: abort the turn.
    ToolUsed,
    Failed(ProviderError),
}

/// Follows the SSE stream of one session. Pure, unit-testable.
pub struct OcAcc {
    session_id: String,
    part_types: HashMap<String, String>,
    roles: HashMap<String, String>,
    pub streamed: String,
}

impl OcAcc {
    #[must_use]
    pub fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_owned(),
            part_types: HashMap::new(),
            roles: HashMap::new(),
            streamed: String::new(),
        }
    }

    pub fn feed(&mut self, ev: &Value) -> OcStep {
        let kind = ev.get("type").and_then(Value::as_str).unwrap_or("");
        let props = ev.get("properties").unwrap_or(&Value::Null);
        let sid = props
            .get("sessionID")
            .or_else(|| props.get("part").and_then(|p| p.get("sessionID")))
            .or_else(|| props.get("info").and_then(|p| p.get("sessionID")))
            .and_then(Value::as_str);
        if sid.is_some_and(|s| s != self.session_id) {
            return OcStep::Continue;
        }
        let id_of = |k: &str| props.get(k).and_then(Value::as_str).map(str::to_owned);
        match kind {
            "message.updated" => {
                if let Some(info) = props.get("info")
                    && let (Some(id), Some(role)) = (
                        info.get("id").and_then(Value::as_str),
                        info.get("role").and_then(Value::as_str),
                    )
                {
                    self.roles.insert(id.to_owned(), role.to_owned());
                }
                OcStep::Continue
            }
            "message.part.updated" => {
                let Some(part) = props.get("part") else {
                    return OcStep::Continue;
                };
                let ptype = part.get("type").and_then(Value::as_str).unwrap_or("");
                if ptype == "tool" {
                    return OcStep::ToolUsed;
                }
                if let Some(id) = part.get("id").and_then(Value::as_str) {
                    self.part_types.insert(id.to_owned(), ptype.to_owned());
                }
                OcStep::Continue
            }
            "message.part.delta" => {
                let part_id = id_of("partID").unwrap_or_default();
                let message_id = id_of("messageID").unwrap_or_default();
                let is_text = self.part_types.get(&part_id).is_some_and(|t| t == "text")
                    && props.get("field").and_then(Value::as_str) == Some("text");
                let not_user = self.roles.get(&message_id).is_none_or(|r| r == "assistant");
                match props.get("delta").and_then(Value::as_str) {
                    Some(d) if is_text && not_user && !d.is_empty() => {
                        self.streamed.push_str(d);
                        OcStep::Delta(d.to_owned())
                    }
                    _ => OcStep::Continue,
                }
            }
            "permission.asked" | "permission.v2.asked" => {
                OcStep::RejectPermission(id_of("id").unwrap_or_default())
            }
            "question.asked" | "question.v2.asked" => {
                OcStep::RejectQuestion(id_of("id").unwrap_or_default())
            }
            "session.error" => match props.get("error") {
                Some(e) => OcStep::Failed(map_opencode_error(e)),
                None => OcStep::Failed(ProviderError::Protocol("OpenCode informó un error".into())),
            },
            _ => OcStep::Continue,
        }
    }
}

/// Final text, usage and error from the `POST /session/{id}/message` reply.
pub fn parse_message_reply(reply: &Value) -> ProviderResult<(String, Option<Usage>)> {
    let info = reply.get("info").unwrap_or(&Value::Null);
    if let Some(err) = info.get("error").filter(|e| !e.is_null()) {
        return Err(map_opencode_error(err));
    }
    let mut text = String::new();
    for p in reply
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let is_text = p.get("type").and_then(Value::as_str) == Some("text");
        let hidden = p.get("synthetic").and_then(Value::as_bool).unwrap_or(false)
            || p.get("ignored").and_then(Value::as_bool).unwrap_or(false);
        if p.get("type").and_then(Value::as_str) == Some("tool") {
            return Err(ProviderError::Blocked(
                "OpenCode intentó usar una herramienta; ORION solo permite texto.".into(),
            ));
        }
        if is_text
            && !hidden
            && let Some(t) = p.get("text").and_then(Value::as_str)
        {
            text.push_str(t);
        }
    }
    let usage = info.get("tokens").filter(|t| t.is_object()).map(|t| Usage {
        input_tokens: t.get("input").and_then(Value::as_f64).map(|v| v as u64),
        output_tokens: t.get("output").and_then(Value::as_f64).map(|v| v as u64),
        source: UsageSource::Official,
    });
    Ok((text, usage))
}

// ----------------------------------------------------------------- server

struct Server {
    child: Mutex<ManagedChild>,
    base: String,
    http: reqwest::Client,
}

impl Server {
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> ProviderResult<Value> {
        let mut rb = self
            .http
            .request(method, format!("{}{path}", self.base))
            .timeout(HTTP_TIMEOUT);
        if let Some(b) = body {
            rb = rb.json(b);
        }
        let resp = rb
            .send()
            .await
            .map_err(|_| ProviderError::Protocol("el servidor de OpenCode no responde".into()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|_| ProviderError::Protocol("respuesta de OpenCode ilegible".into()))?;
        if !status.is_success() {
            return Err(ProviderError::Http {
                status: status.as_u16(),
                message: redact(&text.chars().take(300).collect::<String>()),
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|_| ProviderError::Protocol("respuesta de OpenCode no válida".into()))
    }

    async fn stop(&self) {
        self.child.lock().await.kill().await;
    }
}

fn random_password() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

struct Inner {
    workdir: PathBuf,
    exe_override: Option<PathBuf>,
    server: Mutex<Option<Arc<Server>>>,
    turn_lock: Mutex<()>,
    idle: OnceLock<IdleTimer>,
}

impl Inner {
    fn exe(&self) -> Option<PathBuf> {
        if let Some(p) = &self.exe_override {
            return p.is_file().then(|| p.clone());
        }
        procs::find_executable(&["opencode"], &[])
    }

    fn idle(self: &Arc<Self>) -> &IdleTimer {
        self.idle.get_or_init(|| {
            let weak = Arc::downgrade(self);
            IdleTimer::new(IDLE_TIMEOUT, move || {
                let weak = weak.clone();
                async move {
                    if let Some(inner) = weak.upgrade() {
                        inner.stop().await;
                    }
                }
            })
        })
    }

    async fn stop(&self) {
        let server = self.server.lock().await.take();
        if let Some(s) = server {
            s.stop().await;
        }
    }

    async fn server(self: &Arc<Self>) -> ProviderResult<Arc<Server>> {
        let mut guard = self.server.lock().await;
        if let Some(s) = guard.as_ref() {
            if s.call(Method::GET, "/global/health", None).await.is_ok() {
                return Ok(s.clone());
            }
            s.stop().await;
            *guard = None;
        }
        let exe = self
            .exe()
            .ok_or_else(|| ProviderError::NotInstalled(INSTALL_HINT.into()))?;
        let password = random_password();
        let mut cmd = Command::new(exe);
        cmd.args(["serve", "--hostname", "127.0.0.1", "--port", "0", "--pure"])
            .current_dir(&self.workdir)
            .env("OPENCODE_SERVER_PASSWORD", &password);
        let mut child = procs::spawn_managed(cmd)
            .map_err(|e| ProviderError::Protocol(format!("no se pudo iniciar OpenCode: {e}")))?;
        let Some(stdout) = child.take_stdout() else {
            return Err(ProviderError::Protocol("OpenCode sin salida".into()));
        };
        if let Some(mut stderr) = child.take_stderr() {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            });
        }
        let mut lines = BufReader::new(stdout).lines();
        let base = tokio::time::timeout(START_TIMEOUT, async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(url) = parse_listen_line(&line) {
                    return Some(url);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let Some(base) = base else {
            child.kill().await;
            return Err(ProviderError::Protocol(
                "OpenCode no indicó en qué puerto escucha".into(),
            ));
        };
        // Keep draining stdout so the child never blocks on a full pipe.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

        let token = STANDARD.encode(format!("opencode:{password}"));
        let mut headers = reqwest::header::HeaderMap::new();
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Basic {token}"))
            .map_err(|_| ProviderError::Protocol("cabecera de acceso no válida".into()))?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| ProviderError::Protocol("no se pudo crear el cliente HTTP".into()))?;
        let server = Arc::new(Server {
            child: Mutex::new(child),
            base,
            http,
        });
        *guard = Some(server.clone());
        Ok(server)
    }
}

/// OpenCode as a provider.
pub struct OpenCodeAdapter {
    inner: Arc<Inner>,
}

impl OpenCodeAdapter {
    /// `workdir` must be an empty folder owned by ORION; OpenCode runs inside it.
    #[must_use]
    pub fn new(workdir: PathBuf) -> Self {
        Self::build(workdir, None)
    }

    #[must_use]
    pub fn with_executable(workdir: PathBuf, exe: PathBuf) -> Self {
        Self::build(workdir, Some(exe))
    }

    fn build(workdir: PathBuf, exe_override: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                workdir,
                exe_override,
                server: Mutex::new(None),
                turn_lock: Mutex::new(()),
                idle: OnceLock::new(),
            }),
        }
    }

    async fn catalog(&self) -> ProviderResult<(Arc<Server>, Vec<ModelInfo>)> {
        let server = self.inner.server().await?;
        let cfg = server.call(Method::GET, "/config/providers", None).await?;
        let defaults: HashMap<String, String> = cfg
            .get("default")
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        let models = models_from_providers(&cfg, &defaults);
        Ok((server, models))
    }
}

#[async_trait]
impl ProviderAdapter for OpenCodeAdapter {
    fn id(&self) -> ProviderId {
        ProviderId::OpenCode
    }

    async fn status(&self) -> ProviderStatus {
        let id = self.id();
        if self.inner.exe().is_none() {
            return ProviderStatus {
                provider: id,
                auth: AuthState::NotInstalled {
                    hint: INSTALL_HINT.into(),
                },
                detail: None,
            };
        }
        self.inner.idle().touch();
        let unknown = |reason: String| ProviderStatus {
            provider: id,
            auth: AuthState::Unknown { reason },
            detail: None,
        };
        let (server, models) = match self.catalog().await {
            Ok(v) => v,
            Err(ProviderError::NotInstalled(hint)) => {
                return ProviderStatus {
                    provider: id,
                    auth: AuthState::NotInstalled { hint },
                    detail: None,
                };
            }
            Err(e) => return unknown(e.to_string()),
        };
        let version = server
            .call(Method::GET, "/global/health", None)
            .await
            .ok()
            .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_owned));
        let free = models.iter().filter(|m| m.cost == CostClass::Free).count();
        let auth = if free > 0 {
            AuthState::Connected {
                account: None,
                plan: Some(format!("{free} modelos gratuitos")),
            }
        } else if models.is_empty() {
            AuthState::NotConnected
        } else {
            AuthState::Blocked {
                reason: "OpenCode no ofrece modelos con coste 0 verificable.".into(),
            }
        };
        ProviderStatus {
            provider: id,
            auth,
            detail: version.map(|v| format!("OpenCode {v}")),
        }
    }

    async fn connect(&self) -> ProviderResult<ConnectFlow> {
        if self.inner.exe().is_none() {
            return Err(ProviderError::NotInstalled(INSTALL_HINT.into()));
        }
        Ok(ConnectFlow::Manual {
            instructions: LOGIN_INSTRUCTIONS.into(),
        })
    }

    async fn disconnect(&self) -> ProviderResult<()> {
        self.shutdown().await;
        Err(ProviderError::Blocked(
            "ORION no cierra la sesión de OpenCode. Ejecuta `opencode auth logout` en una terminal."
                .into(),
        ))
    }

    async fn models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.idle().touch();
        let (_server, models) = self.catalog().await?;
        Ok(models)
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
        let _turn = tokio::select! {
            g = self.inner.turn_lock.lock() => g,
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
        };
        let _hold = self.inner.idle().hold();
        if split_model_id(&request.model).is_none() {
            return Err(ProviderError::Protocol(
                "el modelo debe tener la forma proveedor/modelo".into(),
            ));
        }
        let server = tokio::select! {
            s = self.inner.server() => s?,
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
        };
        let result = run_message(&server, &request, &events, &cancel).await;
        let (text, usage) = result?;
        if let Some(u) = usage.clone() {
            let _ = events.send(StreamEvent::Usage(u)).await;
        }
        let _ = events.send(StreamEvent::Done).await;
        Ok(ChatOutcome {
            model: request.model,
            text,
            usage,
        })
    }

    async fn shutdown(&self) {
        self.inner.stop().await;
        if let Some(t) = self.inner.idle.get() {
            t.disarm();
        }
    }
}

async fn run_message(
    server: &Arc<Server>,
    request: &ChatRequest,
    events: &mpsc::Sender<StreamEvent>,
    cancel: &CancellationToken,
) -> ProviderResult<(String, Option<Usage>)> {
    // Tool ids known to this OpenCode, to switch all of them off.
    let tool_names: Vec<String> = server
        .call(Method::GET, "/experimental/tool/ids", None)
        .await
        .ok()
        .and_then(|v| v.as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let body = build_message_body(request, &tool_names)
        .ok_or_else(|| ProviderError::Protocol("modelo no válido".into()))?;

    let session = server
        .call(Method::POST, "/session", Some(&build_session_body()))
        .await?;
    let session_id = session
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Protocol("OpenCode no creó la sesión".into()))?
        .to_owned();

    let outcome = stream_session(server, &session_id, &body, events, cancel).await;
    // Best effort cleanup; the session holds only this conversation.
    let _ = server
        .call(Method::DELETE, &format!("/session/{session_id}"), None)
        .await;
    outcome
}

async fn abort_session(server: &Server, session_id: &str) {
    let _ = server
        .call(Method::POST, &format!("/session/{session_id}/abort"), None)
        .await;
}

async fn stream_session(
    server: &Arc<Server>,
    session_id: &str,
    body: &Value,
    events: &mpsc::Sender<StreamEvent>,
    cancel: &CancellationToken,
) -> ProviderResult<(String, Option<Usage>)> {
    // Subscribe before posting so no event is missed.
    let sse = server
        .http
        .get(format!("{}/event", server.base))
        .header("accept", "text/event-stream")
        .send()
        .await
        .map_err(|_| ProviderError::Protocol("no se pudo abrir el flujo de eventos".into()))?;
    if !sse.status().is_success() {
        return Err(ProviderError::Protocol(
            "el flujo de eventos fue rechazado".into(),
        ));
    }
    let mut stream = sse.bytes_stream();
    let mut parser = SseParser::default();
    let mut acc = OcAcc::new(session_id);

    let message_path = format!("/session/{session_id}/message");
    let post = server.call(Method::POST, &message_path, Some(body));
    tokio::pin!(post);

    let mut failure: Option<ProviderError> = None;
    let reply = loop {
        tokio::select! {
            () = cancel.cancelled() => {
                abort_session(server, session_id).await;
                return Err(ProviderError::Cancelled);
            }
            r = &mut post => break r,
            chunk = stream.next() => {
                let Some(Ok(bytes)) = chunk else {
                    break Err(ProviderError::Protocol("se cortó el flujo de eventos".into()));
                };
                for sse_ev in parser.push(&bytes) {
                    let Ok(ev) = serde_json::from_str::<Value>(&sse_ev.data) else { continue };
                    match acc.feed(&ev) {
                        OcStep::Continue => {}
                        OcStep::Delta(d) => { let _ = events.send(StreamEvent::Delta { text: d }).await; }
                        OcStep::RejectPermission(id) => {
                            let _ = server.call(Method::POST, &format!("/permission/{id}/reply"),
                                Some(&json!({ "reply": "reject" }))).await;
                            failure = Some(blocked());
                        }
                        OcStep::RejectQuestion(id) => {
                            let _ = server.call(Method::POST, &format!("/question/{id}/reject"), None).await;
                            failure = Some(blocked());
                        }
                        OcStep::ToolUsed => failure = Some(blocked()),
                        OcStep::Failed(e) => failure = Some(e),
                    }
                    if failure.is_some() { break; }
                }
                if let Some(e) = failure.take() {
                    abort_session(server, session_id).await;
                    return Err(e);
                }
            }
        }
    };
    let reply = reply?;
    let (text, usage) = parse_message_reply(&reply)?;
    // Deltas not seen through SSE (it can lag behind the reply): send the rest.
    if !text.is_empty() && text != acc.streamed {
        let tail = text.strip_prefix(acc.streamed.as_str()).unwrap_or(&text);
        let _ = events
            .send(StreamEvent::Delta {
                text: tail.to_owned(),
            })
            .await;
    }
    Ok((text, usage))
}

fn blocked() -> ProviderError {
    ProviderError::Blocked(
        "OpenCode pidió permiso o usó una herramienta. ORION solo permite respuestas de texto, \
         así que se canceló."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, input: f64, output: f64) -> Value {
        json!({"id": id, "name": id, "family": "x", "cost": {"input": input, "output": output,
            "cache": {"read": 0, "write": 0}, "tiers": []}})
    }

    #[test]
    fn excluded_providers() {
        for p in [
            "anthropic",
            "ollama",
            "ollama-cloud",
            "github-copilot",
            "copilot",
            "nvidia",
            "Anthropic",
        ] {
            assert!(is_excluded_provider(p), "{p}");
            assert!(classify_model(p, &model("m", 0.0, 0.0), false).is_none());
        }
        assert!(!is_excluded_provider("opencode"));
        assert!(!is_excluded_provider("openrouter"));
    }

    #[test]
    fn claude_models_are_dropped_anywhere() {
        assert!(classify_model("opencode", &model("claude-sonnet-5-5", 0.0, 0.0), false).is_none());
        let mut m = model("x", 0.0, 0.0);
        m["name"] = json!("Claude Foo");
        assert!(classify_model("opencode", &m, false).is_none());
    }

    #[test]
    fn free_needs_zero_everywhere() {
        let free = classify_model("opencode", &model("big-pickle", 0.0, 0.0), false);
        assert_eq!(free.as_ref().map(|m| m.cost), Some(CostClass::Free));
        assert!(
            free.as_ref()
                .is_some_and(|m| m.cost_evidence.contains("cost.input=0"))
        );
        assert_eq!(free.map(|m| m.id), Some("opencode/big-pickle".to_owned()));

        let mut with_tier = model("t", 0.0, 0.0);
        with_tier["cost"]["tiers"] =
            json!([{"input": 4, "output": 12, "tier": {"type":"context","size":1}}]);
        assert_eq!(
            classify_model("opencode", &with_tier, false).map(|m| m.cost),
            Some(CostClass::Paid)
        );

        let paid = classify_model("opencode", &model("p", 2.0, 6.0), false);
        assert_eq!(paid.map(|m| m.cost), Some(CostClass::Paid));

        let no_cost = json!({"id":"n","name":"n"});
        assert_eq!(
            classify_model("opencode", &no_cost, false).map(|m| m.cost),
            Some(CostClass::Unknown)
        );
        let half = json!({"id":"h","name":"h","cost":{"input":0}});
        assert_eq!(
            classify_model("opencode", &half, false).map(|m| m.cost),
            Some(CostClass::Paid)
        );
    }

    #[test]
    fn openai_is_never_plan_included_without_verification() {
        let zero = classify_model("openai", &model("gpt", 0.0, 0.0), false);
        assert_eq!(zero.map(|m| m.cost), Some(CostClass::Unknown));
        let priced = classify_model("openai", &model("gpt", 2.0, 8.0), false);
        assert_eq!(priced.map(|m| m.cost), Some(CostClass::Paid));
        let verified = classify_model("openai", &model("gpt", 0.0, 0.0), true);
        assert_eq!(
            verified.as_ref().map(|m| m.cost),
            Some(CostClass::PlanIncluded)
        );
        assert!(verified.is_some_and(|m| m.cost_evidence.contains("comparte cuota")));
    }

    #[test]
    fn catalog_sorts_usable_first_and_marks_default() {
        let cfg = json!({"providers":[
            {"id":"opencode","models":{"a":model("a",1.0,1.0),"big-pickle":model("big-pickle",0.0,0.0)}},
            {"id":"nvidia","models":{"z":model("z",0.0,0.0)}}
        ],"default":{"opencode":"big-pickle"}});
        let defaults: HashMap<String, String> =
            [("opencode".to_owned(), "big-pickle".to_owned())].into();
        let m = models_from_providers(&cfg, &defaults);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].id, "opencode/big-pickle");
        assert!(m[0].is_default);
        assert_eq!(m[1].cost, CostClass::Paid);
    }

    #[test]
    fn listen_line_and_model_split() {
        assert_eq!(
            parse_listen_line("opencode server listening on http://127.0.0.1:4096"),
            Some("http://127.0.0.1:4096".to_owned())
        );
        assert_eq!(
            parse_listen_line("opencode server listening on http://0.0.0.0:4096"),
            None
        );
        assert_eq!(parse_listen_line("hello"), None);
        assert_eq!(
            split_model_id("openrouter/meta/llama:free"),
            Some(("openrouter", "meta/llama:free"))
        );
        assert_eq!(split_model_id("sinbarra"), None);
    }

    #[test]
    fn session_denies_everything_and_tools_are_off() {
        let s = build_session_body();
        assert_eq!(s["permission"][0]["action"], "deny");
        assert_eq!(s["permission"][0]["permission"], "*");
        let req = ChatRequest {
            model: "opencode/big-pickle".into(),
            instructions: "Eres ORION.".into(),
            context: String::new(),
            messages: vec![crate::provider::ChatMessage {
                role: "user".into(),
                content: "hola".into(),
            }],
            max_output_tokens: None,
        };
        let Some(b) = build_message_body(&req, &["mi_tool".to_owned()]) else {
            panic!("body");
        };
        assert_eq!(b["model"]["providerID"], "opencode");
        assert_eq!(b["model"]["modelID"], "big-pickle");
        assert_eq!(b["parts"][0]["text"], "hola");
        assert_eq!(b["tools"]["bash"], false);
        assert_eq!(b["tools"]["mi_tool"], false);
        assert!(
            b["tools"]
                .as_object()
                .is_some_and(|o| o.values().all(|v| v == &Value::Bool(false)))
        );
    }

    #[test]
    fn sse_events_drive_deltas_and_rejections() {
        let mut acc = OcAcc::new("ses_1");
        acc.feed(&json!({"type":"message.updated","properties":{"sessionID":"ses_1","info":{"id":"msg_a","role":"assistant","sessionID":"ses_1"}}}));
        acc.feed(&json!({"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_1","sessionID":"ses_1","messageID":"msg_a","type":"text","text":""}}}));
        acc.feed(&json!({"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_r","sessionID":"ses_1","messageID":"msg_a","type":"reasoning","text":""}}}));
        let d = acc.feed(&json!({"type":"message.part.delta","properties":{"sessionID":"ses_1","messageID":"msg_a","partID":"prt_1","field":"text","delta":"Hola"}}));
        assert_eq!(d, OcStep::Delta("Hola".into()));
        let r = acc.feed(&json!({"type":"message.part.delta","properties":{"sessionID":"ses_1","messageID":"msg_a","partID":"prt_r","field":"text","delta":"pienso"}}));
        assert_eq!(r, OcStep::Continue);
        let other = acc.feed(&json!({"type":"message.part.delta","properties":{"sessionID":"ses_2","messageID":"msg_a","partID":"prt_1","field":"text","delta":"x"}}));
        assert_eq!(other, OcStep::Continue);
        assert_eq!(acc.streamed, "Hola");
        assert_eq!(
            acc.feed(&json!({"type":"permission.asked","properties":{"id":"per_1","sessionID":"ses_1","permission":"bash","patterns":[],"metadata":{},"always":[]}})),
            OcStep::RejectPermission("per_1".into())
        );
        assert_eq!(
            acc.feed(&json!({"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_t","sessionID":"ses_1","messageID":"msg_a","type":"tool","callID":"c","tool":"bash","state":{}}}})),
            OcStep::ToolUsed
        );
    }

    #[test]
    fn user_message_deltas_are_ignored() {
        let mut acc = OcAcc::new("ses_1");
        acc.feed(&json!({"type":"message.updated","properties":{"sessionID":"ses_1","info":{"id":"msg_u","role":"user","sessionID":"ses_1"}}}));
        acc.feed(&json!({"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_u","sessionID":"ses_1","messageID":"msg_u","type":"text","text":"hola"}}}));
        let d = acc.feed(&json!({"type":"message.part.delta","properties":{"sessionID":"ses_1","messageID":"msg_u","partID":"prt_u","field":"text","delta":"hola"}}));
        assert_eq!(d, OcStep::Continue);
    }

    #[test]
    fn reply_parsing_and_errors() {
        let ok = json!({"info":{"tokens":{"input":12,"output":5,"reasoning":0,"cache":{"read":0,"write":0}}},
            "parts":[{"type":"text","text":"Ho"},{"type":"text","text":"la"},{"type":"text","text":"oculto","synthetic":true},{"type":"reasoning","text":"x"}]});
        let (t, u) = parse_message_reply(&ok).unwrap_or_default();
        assert_eq!(t, "Hola");
        assert_eq!(u.as_ref().and_then(|u| u.input_tokens), Some(12));
        assert_eq!(u.map(|u| u.source), Some(UsageSource::Official));

        let tool = json!({"info":{},"parts":[{"type":"tool","tool":"bash"}]});
        assert!(matches!(
            parse_message_reply(&tool),
            Err(ProviderError::Blocked(_))
        ));

        let rate = json!({"info":{"error":{"name":"APIError","data":{"message":"slow down","statusCode":429,"isRetryable":true}}},"parts":[]});
        assert!(matches!(
            parse_message_reply(&rate),
            Err(ProviderError::QuotaExhausted(_))
        ));
        let auth = json!({"info":{"error":{"name":"ProviderAuthError","data":{"providerID":"x","message":"m"}}},"parts":[]});
        assert_eq!(
            parse_message_reply(&auth).err(),
            Some(ProviderError::AuthExpired)
        );
        let server = json!({"name":"APIError","data":{"message":"boom sk-abcdefghijklmnopqrstuvwxyz","statusCode":500,"isRetryable":false}});
        assert!(
            matches!(map_opencode_error(&server), ProviderError::Http { status: 500, message } if !message.contains("abcdefghijklmnop"))
        );
    }

    #[test]
    fn password_is_random_and_long() {
        let a = random_password();
        let b = random_password();
        assert_ne!(a, b);
        assert!(a.len() >= 40);
    }

    #[test]
    fn missing_executable_reports_not_installed() {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            let a = OpenCodeAdapter::with_executable(
                std::env::temp_dir(),
                PathBuf::from("Z:\\no\\existe\\opencode.exe"),
            );
            assert!(matches!(
                a.status().await.auth,
                AuthState::NotInstalled { .. }
            ));
            assert!(matches!(
                a.connect().await,
                Err(ProviderError::NotInstalled(_))
            ));
        });
    }
}
