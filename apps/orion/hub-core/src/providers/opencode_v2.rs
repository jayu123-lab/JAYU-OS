//! OpenCode 2.x pieces of the OpenCode adapter (`opencode serve`, API under
//! `/api/*`).
//!
//! Verified live against OpenCode 2.5.1 (private server of this test run, no
//! message ever sent to a model except the one ignored real test):
//! - stdout line `server listening on http://127.0.0.1:PORT`;
//! - HTTP basic auth, user `opencode`, password from `OPENCODE_SERVER_PASSWORD`
//!   (401 without it, with another user, with another password and with a
//!   bearer token);
//! - `GET /api/info` = `{version, pid, hostname, urls, paths, capabilities}`;
//! - `GET /api/model` = `{location, data: [Model.Info]}` (connected providers
//!   only), with `cost` as an ARRAY of tiers and `limit.output`;
//! - the SSE stream (`GET /api/event`) is global: every frame is
//!   `data: {"id","created","type","data":{...},"durable"?}`, there are
//!   `: heartbeat` comments and the first event is `server.connected`;
//! - `POST /api/session/{id}/prompt` only takes `text` (+ files/agents/skills):
//!   the model and the agent are chosen when the session is created, and the
//!   per-request system text travels as an instruction entry
//!   (`PUT /api/experimental/session/{id}/instructions/entries/{key}`);
//! - `POST .../prompt` does NOT wait for the answer: the turn ends with
//!   `session.execution.succeeded|failed|interrupted` on the SSE stream.
//!
//! Isolation: ORION starts its own server with `OPENCODE_CONFIG_DIR` pointing to
//! a folder it owns (one `opencode.json`: no MCP, no plugins, no skills, every
//! permission set to `ask` and never answered, MCP/skills/web search switched off
//! by policy). With
//! that variable set the owner's global configuration is NOT read: the live
//! `GET /api/config` lists only that document (plus a built-in entry without
//! path). The built-in entry declares `opencode_console` as an MCP server, but
//! the `mcp.use` policy keeps `GET /api/mcp` empty. `check_isolation` repeats
//! those checks on every start and the server is not handed out if they fail.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::opencode::{
    CLEANUP_TIMEOUT, CONTEXT_PREFIX, CostVerdict, HTTP_TIMEOUT, MAX_RETRY_ATTEMPT, MESSAGE_TIMEOUT,
    Server, blocked, check_cost, classify_with, ensure_current, split_model_id, walk_cost,
};
use crate::lifecycle::Lifecycle;
use crate::procs::SseParser;
use crate::provider::{
    ChatRequest, CostClass, ModelInfo, ProviderError, ProviderResult, StreamEvent, Usage,
    UsageSource,
};
use crate::redact::redact;

/// Agent defined by the isolation config; every session uses it.
pub const AGENT: &str = "orion";
/// Key of the instruction entry that carries the system text of one turn.
const INSTRUCTION_KEY: &str = "orion";
/// Environment the child must NOT inherit: any of them could point OpenCode at
/// a configuration or permission set that is not ORION's.
pub const ENV_REMOVE: [&str; 5] = [
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_CONTENT",
    "OPENCODE_PERMISSION",
    "OPENCODE_SERVER_USERNAME",
    "OPENCODE_CLIENT",
];
/// Environment ORION sets (besides the password and the config folder).
pub const ENV_SET: [(&str, &str); 6] = [
    ("OPENCODE_DISABLE_PROJECT_CONFIG", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE_PROMPT", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1"),
    ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
    ("OPENCODE_DISABLE_FILEWATCHER", "1"),
];
/// Turn instructions appended to what ORION asks (same text as the 1.x path).
const TEXT_ONLY: &str = "Responde solo con texto. No tienes herramientas ni permisos.";
const FREE_LIMIT_MESSAGE: &str = "OpenCode informa que se agotó el uso gratuito de este modelo. \
    ORION no se suscribe ni paga.";

// ----------------------------------------------------------- configuration

/// Every action asks. ORION never answers a request with "allow": the adapter
/// rejects every `permission.asked` and ends the turn. (A deny-all rule makes
/// OpenCode drop the free plan: seen live, "Free usage limit reached".)
fn ask_rules() -> Value {
    json!([{ "action": "*", "resource": "*", "effect": "ask" }])
}

/// The only configuration OpenCode 2.x is given (`OPENCODE_CONFIG_DIR`).
#[must_use]
pub fn isolation_config() -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "default_agent": AGENT,
        "permissions": ask_rules(),
        "policies": [
            { "action": "mcp.use", "resource": "*", "effect": "deny" },
            { "action": "skill.use", "resource": "*", "effect": "deny" },
            { "action": "websearch.use", "resource": "*", "effect": "deny" }
        ],
        "agents": {
            AGENT: { "mode": "primary", "system": TEXT_ONLY, "permissions": ask_rules() }
        },
        "mcp": { "servers": {} },
        "plugins": [],
        "skills": [],
        "instructions": [],
        "snapshots": false,
        "automations": false,
        "share": "disabled",
        "update": "disable",
        "lsp": false,
        "formatter": false,
        "websearch": false
    })
}

/// Writes `opencode.json` into `dir` (created if missing), replacing what was
/// there: the file is ORION's, never the user's.
///
/// # Errors
/// Any I/O error.
pub async fn write_config(dir: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let text = serde_json::to_string_pretty(&isolation_config()).map_err(std::io::Error::other)?;
    tokio::fs::write(dir.join("opencode.json"), text).await
}

/// Path as a comparable string (separators, `\\?\` prefix and case).
fn norm(p: &str) -> String {
    let s = p.replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    s.trim_end_matches('/').to_lowercase()
}

/// True when any object inside `v` has `"effect": "allow"`.
fn grants_allow(v: &Value) -> bool {
    match v {
        Value::Object(o) => {
            o.get("effect").and_then(Value::as_str) == Some("allow") || o.values().any(grants_allow)
        }
        Value::Array(a) => a.iter().any(grants_allow),
        _ => false,
    }
}

/// Checks what a running 2.x server really loaded: `config` is `GET /api/config`,
/// `mcp` is `GET /api/mcp`, `plugins` is `GET /api/plugin`. `Err` says why the
/// isolation does not hold.
///
/// # Errors
/// A text for the user when the server reads configuration that is not ORION's,
/// has an MCP server or a plugin that is not built in, or grants any
/// permission (`allow`) or lacks the `ask`/`deny` rule for every action.
pub fn check_isolation(
    config: &Value,
    mcp: &Value,
    plugins: &Value,
    dir: &Path,
) -> Result<(), String> {
    let entries = config
        .as_array()
        .ok_or("GET /api/config no devolvió una lista")?;
    let dir_n = norm(&dir.to_string_lossy());
    let doc_n = format!("{dir_n}/opencode.json");
    let mut ours = false;
    for e in entries {
        // Built-in entries included: nothing may grant a permission.
        if grants_allow(e) {
            return Err("OpenCode tiene un permiso concedido («allow»)".into());
        }
        let Some(path) = e.get("path").and_then(Value::as_str) else {
            continue; // built-in entry (no file on disk)
        };
        let p = norm(path);
        if p != doc_n && p != dir_n {
            return Err(format!("OpenCode lee configuración fuera de ORION: {path}"));
        }
        let info = e.get("info").unwrap_or(&Value::Null);
        if p == doc_n {
            let has_rule = |rules: Option<&Value>, effects: &[&str]| {
                rules.and_then(Value::as_array).is_some_and(|a| {
                    a.iter().any(|r| {
                        r.get("action").and_then(Value::as_str) == Some("*")
                            && r.get("resource").and_then(Value::as_str) == Some("*")
                            && r.get("effect")
                                .and_then(Value::as_str)
                                .is_some_and(|e| effects.contains(&e))
                    })
                })
            };
            let agent = info.get("agents").and_then(|a| a.get(AGENT));
            let mcp_off = info
                .get("policies")
                .and_then(Value::as_array)
                .is_some_and(|a| {
                    a.iter().any(|r| {
                        r.get("action").and_then(Value::as_str) == Some("mcp.use")
                            && r.get("effect").and_then(Value::as_str) == Some("deny")
                    })
                });
            if !has_rule(info.get("permissions"), &["ask", "deny"])
                || !has_rule(agent.and_then(|a| a.get("permissions")), &["ask", "deny"])
                || !mcp_off
            {
                return Err(
                    "la configuración de ORION no llegó con los permisos en «preguntar»".into(),
                );
            }
            ours = true;
        }
        if info
            .get("plugins")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            return Err("OpenCode cargó plugins que no son de ORION".into());
        }
    }
    if !ours {
        return Err("OpenCode no cargó la configuración de ORION".into());
    }
    let listed = |v: &Value| v.get("data").and_then(Value::as_array).cloned();
    match listed(mcp) {
        Some(a) if a.is_empty() => {}
        _ => return Err("OpenCode tiene servidores MCP activos".into()),
    }
    match listed(plugins) {
        Some(a)
            if a.iter().all(|p| {
                p.get("source")
                    .and_then(|s| s.get("type"))
                    .and_then(Value::as_str)
                    == Some("builtin")
            }) => {}
        _ => return Err("OpenCode tiene plugins que no son propios".into()),
    }
    Ok(())
}

/// Strict reading of `GET /api/info`: `version` (string), `pid` (integer) and
/// `urls` (array) are all there. Anything else (an HTML page, empty body...) is
/// not a healthy 2.x server.
#[must_use]
pub fn parse_info(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|v| {
        v.get("version").is_some_and(Value::is_string)
            && v.get("pid").is_some_and(Value::is_u64)
            && v.get("urls").is_some_and(Value::is_array)
    })
}

// ----------------------------------------------------------------- catalog

/// What the `cost` array of a 2.x model says (one object per tier; `tier` is
/// metadata). Empty, missing or malformed is `Unknown`.
#[must_use]
pub fn cost_verdict(model: &Value) -> CostVerdict {
    let Some(tiers) = model
        .get("cost")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    else {
        return CostVerdict::Unknown;
    };
    let (mut positive, mut unclear) = (false, false);
    for t in tiers {
        match t.as_object() {
            Some(o) => {
                let (p, u) = walk_cost(o, false);
                positive |= p;
                unclear |= u;
            }
            None => unclear = true,
        }
    }
    if positive {
        CostVerdict::Positive
    } else if unclear {
        CostVerdict::Unknown
    } else {
        CostVerdict::Zero
    }
}

/// Classifies one `Model.Info`, or `None` when it is not offered (excluded
/// provider, Claude, disabled, not a chat model).
#[must_use]
pub fn classify_model(model: &Value) -> Option<ModelInfo> {
    if model.get("enabled") == Some(&Value::Bool(false)) {
        return None;
    }
    if model
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t != "chat")
    {
        return None;
    }
    let provider = model.get("providerID").and_then(Value::as_str)?;
    let raw = model.get("modelID").and_then(Value::as_str)?;
    classify_with(provider, raw, model, cost_verdict(model), false)
}

/// Models from `GET /api/model`, usable ones first. `default` is the
/// `provider/model` the server prefers.
#[must_use]
pub fn models_from_api(result: &Value, default: Option<&str>) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = result
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(classify_model)
        .collect();
    for m in &mut out {
        m.is_default = m.cost == CostClass::Free && default == Some(m.id.as_str());
    }
    out.sort_by_key(|m| match m.cost {
        CostClass::Free | CostClass::PlanIncluded => 0,
        CostClass::Unknown => 1,
        CostClass::Paid => 2,
    });
    out
}

/// `provider/model` of a `GET /api/model/default` answer.
fn default_of(v: &Value) -> Option<String> {
    let d = v.get("data")?;
    Some(format!(
        "{}/{}",
        d.get("providerID")?.as_str()?,
        d.get("modelID")?.as_str()?
    ))
}

pub(super) async fn catalog(server: &Server) -> ProviderResult<Vec<ModelInfo>> {
    let all = server.call(Method::GET, "/api/model", None).await?;
    let default = server
        .call(Method::GET, "/api/model/default", None)
        .await
        .ok()
        .and_then(|v| default_of(&v));
    Ok(models_from_api(&all, default.as_deref()))
}

/// Same rule as the 1.x path, on the catalog of THIS instance (see
/// `opencode::check_cost`).
pub(super) async fn verify_model_cost(
    server: &Server,
    model: &str,
    reserved: Option<u64>,
) -> ProviderResult<()> {
    let all = server
        .call(Method::GET, "/api/model", None)
        .await
        .map_err(|_| {
            ProviderError::CostBlocked(format!(
                "no se pudo comprobar el precio del modelo en el servidor de OpenCode ({model})"
            ))
        })?;
    check_cost(&models_from_api(&all, None), model, reserved)
}

// ------------------------------------------------------------------ bodies

/// Body of `POST /api/session`: model and agent are fixed here, every
/// permission asks (and ORION rejects), title "ORION".
#[must_use]
pub fn build_session_body(provider: &str, model: &str) -> Value {
    json!({
        "title": "ORION",
        "agent": AGENT,
        "model": { "id": model, "providerID": provider },
        "permissions": ask_rules(),
    })
}

/// System text of the turn (instruction entry). The memory context is NOT in it.
#[must_use]
pub fn build_instructions(request: &ChatRequest) -> String {
    format!("{}\n\n{TEXT_ONLY}", request.instructions)
}

/// Body of `POST /api/session/{id}/prompt`. 2.x has one `text`: the memory
/// context goes first, labelled as data, and the conversation after it.
#[must_use]
pub fn build_prompt_body(request: &ChatRequest) -> Value {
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
    let text = if request.context.trim().is_empty() {
        prompt
    } else {
        format!(
            "{CONTEXT_PREFIX}\n{}\n\nMensaje del usuario:\n{prompt}",
            request.context
        )
    };
    json!({ "text": text })
}

// ------------------------------------------------------------------ errors

/// Maps a `Session.StructuredError` (`type`, `message`, `status`).
#[must_use]
pub fn map_structured_error(err: &Value) -> ProviderError {
    let kind = err
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let message = err.get("message").and_then(Value::as_str).unwrap_or("");
    let lower = message.to_lowercase();
    let status = err.get("status").and_then(Value::as_u64).unwrap_or(0);
    let shown: String = redact(message).chars().take(300).collect();
    if kind.contains("free_tier")
        || lower.contains("free usage exceeded")
        || lower.contains("free usage limit")
    {
        ProviderError::QuotaExhausted(FREE_LIMIT_MESSAGE.into())
    } else if status == 401 || status == 403 || kind.contains("auth") {
        ProviderError::AuthExpired
    } else if status == 429 || lower.contains("quota") || lower.contains("rate limit") {
        ProviderError::QuotaExhausted(shown)
    } else if kind.contains("abort") || kind.contains("interrupt") {
        ProviderError::Cancelled
    } else if status >= 400 {
        ProviderError::Http {
            status: u16::try_from(status).unwrap_or(500),
            message: shown,
        }
    } else if lower.contains("network")
        || lower.contains("econnrefused")
        || lower.contains("fetch failed")
    {
        ProviderError::Offline
    } else {
        ProviderError::Protocol(if shown.trim().is_empty() {
            "OpenCode informó un error".into()
        } else {
            shown
        })
    }
}

// --------------------------------------------------------------- SSE events

/// What to do after one SSE event.
#[derive(Debug, PartialEq)]
pub enum V2Step {
    Continue,
    /// `server.connected`: the subscription is live, the prompt can go.
    Connected,
    Delta(String),
    /// Reject this permission request (id) and abort the turn.
    RejectPermission(String),
    /// Cancel this form (id) and abort the turn.
    CancelForm(String),
    /// A tool was announced or ran: abort the turn.
    ToolUsed,
    /// The turn ended well.
    Done,
    Failed(ProviderError),
}

/// Follows the global SSE stream for ONE session. Pure, unit-testable.
pub struct V2Acc {
    session_id: String,
    /// Every text delta seen, in order.
    pub streamed: String,
    /// `session.text.ended` texts, in order of arrival.
    ended: Vec<String>,
    /// The turn is known to have started (`execution.started`, `step.started`).
    started: bool,
    tokens: Option<(u64, u64)>,
    /// Last `session.step.failed` (a later retry may still succeed).
    step_error: Option<ProviderError>,
}

impl V2Acc {
    #[must_use]
    pub fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_owned(),
            streamed: String::new(),
            ended: Vec::new(),
            started: false,
            tokens: None,
            step_error: None,
        }
    }

    /// The answer: the finished text parts, or what was streamed.
    #[must_use]
    pub fn final_text(&self) -> String {
        if self.ended.iter().any(|t| !t.is_empty()) {
            self.ended.concat()
        } else {
            self.streamed.clone()
        }
    }

    /// Tokens of the finished steps (official figures of the provider).
    #[must_use]
    pub fn usage(&self) -> Option<Usage> {
        self.tokens.map(|(i, o)| Usage {
            input_tokens: Some(i),
            output_tokens: Some(o),
            source: UsageSource::Official,
        })
    }

    pub fn feed(&mut self, ev: &Value) -> V2Step {
        let kind = ev.get("type").and_then(Value::as_str).unwrap_or("");
        let data = ev.get("data").unwrap_or(&Value::Null);
        if kind == "server.connected" {
            return V2Step::Connected;
        }
        // The stream is global: only this session's events count.
        let sid = data
            .get("sessionID")
            .or_else(|| data.get("form").and_then(|f| f.get("sessionID")))
            .and_then(Value::as_str);
        if sid != Some(self.session_id.as_str()) {
            return V2Step::Continue;
        }
        let text_of = |k: &str| data.get(k).and_then(Value::as_str).map(str::to_owned);
        match kind {
            "session.execution.started" | "session.step.started" => {
                self.started = true;
                V2Step::Continue
            }
            "session.text.delta" => match data.get("delta").and_then(Value::as_str) {
                Some(d) if !d.is_empty() => {
                    self.streamed.push_str(d);
                    V2Step::Delta(d.to_owned())
                }
                _ => V2Step::Continue,
            },
            "session.text.ended" => {
                if let Some(t) = text_of("text") {
                    self.ended.push(t);
                }
                V2Step::Continue
            }
            "session.step.ended" => {
                if let Some(t) = data.get("tokens") {
                    let n = |k: &str| t.get(k).and_then(Value::as_f64).map_or(0, |v| v as u64);
                    let (i, o) = self.tokens.unwrap_or((0, 0));
                    self.tokens = Some((i + n("input"), o + n("output")));
                }
                V2Step::Continue
            }
            "session.tool.input.started"
            | "session.tool.input.delta"
            | "session.tool.input.ended"
            | "session.tool.called"
            | "session.tool.success"
            | "session.tool.failed" => V2Step::ToolUsed,
            "permission.asked" => V2Step::RejectPermission(text_of("id").unwrap_or_default()),
            "form.created" => V2Step::CancelForm(
                data.get("form")
                    .and_then(|f| f.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            "session.status" => retry_status(data.get("status"), None),
            "session.retry.scheduled" => {
                let attempt = data.get("attempt").and_then(Value::as_u64).unwrap_or(1);
                retry_status(
                    Some(&json!({
                        "type": "retry",
                        "attempt": attempt,
                        "message": data
                            .get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    })),
                    data.get("error"),
                )
            }
            "session.step.failed" => {
                self.step_error = data.get("error").map(map_structured_error);
                V2Step::Continue
            }
            "session.execution.failed" => V2Step::Failed(match data.get("error") {
                Some(e) => map_structured_error(e),
                None => self
                    .step_error
                    .take()
                    .unwrap_or_else(|| ProviderError::Protocol("OpenCode informó un error".into())),
            }),
            "session.execution.interrupted" => {
                let reason = data.get("reason").and_then(Value::as_str).unwrap_or("");
                V2Step::Failed(if reason == "user" {
                    ProviderError::Cancelled
                } else {
                    ProviderError::Protocol(format!(
                        "OpenCode interrumpió la respuesta (motivo: {})",
                        if reason.is_empty() {
                            "desconocido"
                        } else {
                            reason
                        }
                    ))
                })
            }
            "session.execution.succeeded" => V2Step::Done,
            // `idle` alone proves nothing (it can precede the start).
            "session.idle"
                if self.started || !self.streamed.is_empty() || !self.ended.is_empty() =>
            {
                match self.step_error.take() {
                    Some(e) => V2Step::Failed(e),
                    None => V2Step::Done,
                }
            }
            _ => V2Step::Continue,
        }
    }
}

/// Reaction to a retry. OpenCode retries a failing request on its own; ORION
/// never follows an offered subscription and gives up early.
fn retry_status(status: Option<&Value>, error: Option<&Value>) -> V2Step {
    let Some(status) = status.filter(|s| s.get("type").and_then(Value::as_str) == Some("retry"))
    else {
        return V2Step::Continue;
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_owned();
    let message = text(status.get("message"));
    let reason = text(status.get("action").and_then(|a| a.get("reason")));
    let kind = text(error.and_then(|e| e.get("type")));
    if reason == "free_tier_limit"
        || kind.to_lowercase().contains("free_tier")
        || message.to_lowercase().contains("free usage exceeded")
    {
        return V2Step::Failed(ProviderError::QuotaExhausted(FREE_LIMIT_MESSAGE.into()));
    }
    let attempt = status.get("attempt").and_then(Value::as_u64).unwrap_or(1);
    if attempt > MAX_RETRY_ATTEMPT {
        let shown: String = redact(&message).chars().take(200).collect();
        let shown = if shown.trim().is_empty() {
            "sin detalle".to_owned()
        } else {
            shown
        };
        return V2Step::Failed(ProviderError::Protocol(format!(
            "OpenCode no consiguió responder tras varios intentos: {shown}"
        )));
    }
    V2Step::Continue
}

// -------------------------------------------------------------------- turn

/// Runs one message. Returns the outcome and whether the session was cleaned up
/// with the provider's confirmation (`false`: the caller must stop the server).
pub(super) async fn run_message(
    server: &Arc<Server>,
    life: &Arc<Lifecycle<Server>>,
    request: &ChatRequest,
    events: &mpsc::Sender<StreamEvent>,
    cancel: &CancellationToken,
) -> (ProviderResult<(String, Option<Usage>)>, bool) {
    if let Err(e) = ensure_current(life, server) {
        return (Err(e), true);
    }
    // The price is checked in THE SAME instance that will get the message.
    let cost = tokio::select! {
        r = verify_model_cost(server, &request.model, request.reserved_output_tokens) => r,
        () = cancel.cancelled() => Err(ProviderError::Cancelled),
    };
    if let Err(e) = cost {
        return (Err(e), true);
    }
    // The MCP list can fill a moment after the start (the account's remote
    // configuration arrives late, seen live at ~2 s): no MCP server may be
    // active when a turn begins.
    let mcp_empty = server
        .call(Method::GET, "/api/mcp", None)
        .await
        .is_ok_and(|v| {
            v.get("data")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        });
    if !mcp_empty {
        return (
            Err(ProviderError::Blocked(
                "OpenCode tiene servidores MCP activos; ORION no envía el mensaje.".into(),
            )),
            true,
        );
    }
    let Some((provider, model)) = split_model_id(&request.model) else {
        return (
            Err(ProviderError::Protocol("modelo no válido".into())),
            true,
        );
    };
    // The checks above awaited: the server may have started to stop meanwhile.
    if let Err(e) = ensure_current(life, server) {
        return (Err(e), true);
    }
    let session = match server
        .call(
            Method::POST,
            "/api/session",
            Some(&build_session_body(provider, model)),
        )
        .await
    {
        Ok(s) => s,
        Err(e) => return (Err(e), true),
    };
    let Some(session_id) = session
        .get("data")
        .and_then(|d| d.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return (
            Err(ProviderError::Protocol("OpenCode no creó la sesión".into())),
            false,
        );
    };

    let outcome = stream_session(server, life, &session_id, request, events, cancel).await;
    // Every way out that is not a complete answer may leave the model running:
    // interrupt and wait for the provider to confirm (deadline of its own),
    // then delete the session.
    let clean = interrupt_and_delete(server, &session_id, outcome.is_err()).await;
    (outcome, clean)
}

/// `POST /api/session/{id}/interrupt` (when `interrupt`) and
/// `DELETE /api/session/{id}`; each has its own deadline. True only when the
/// provider confirmed (2xx) both. A session that cannot be deleted is archived
/// (best effort) so it does not stay in the user's list.
async fn interrupt_and_delete(server: &Server, session_id: &str, interrupt: bool) -> bool {
    async fn confirmed(req: reqwest::RequestBuilder) -> bool {
        matches!(
            tokio::time::timeout(CLEANUP_TIMEOUT, req.send()).await,
            Ok(Ok(r)) if r.status().is_success()
        )
    }
    let session = format!("{}/api/session/{session_id}", server.base);
    if interrupt && !confirmed(server.http.post(format!("{session}/interrupt"))).await {
        return false;
    }
    if confirmed(server.http.delete(&session)).await {
        return true;
    }
    let _ = confirmed(
        server
            .http
            .patch(&session)
            .json(&json!({ "archived": true })),
    )
    .await;
    false
}

async fn stream_session(
    server: &Arc<Server>,
    life: &Arc<Lifecycle<Server>>,
    session_id: &str,
    request: &ChatRequest,
    events: &mpsc::Sender<StreamEvent>,
    cancel: &CancellationToken,
) -> ProviderResult<(String, Option<Usage>)> {
    // Subscribe first; the prompt goes only after `server.connected`.
    let sse = server
        .http
        .get(format!("{}/api/event", server.base))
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
    let mut acc = V2Acc::new(session_id);
    let mut pending: VecDeque<Value> = VecDeque::new();
    let mut posted = false;
    let mut deadline = tokio::time::Instant::now() + HTTP_TIMEOUT;
    let mut timeout_msg = "OpenCode no confirmó el flujo de eventos a tiempo".to_owned();

    loop {
        while let Some(ev) = pending.pop_front() {
            #[cfg(test)]
            trace(&ev, session_id);
            match acc.feed(&ev) {
                V2Step::Continue => {}
                V2Step::Connected => {
                    if posted {
                        continue;
                    }
                    posted = true;
                    let sent = tokio::select! {
                        r = post_prompt(server, life, session_id, request) => r,
                        () = cancel.cancelled() => Err(ProviderError::Cancelled),
                    };
                    sent?;
                    deadline = tokio::time::Instant::now() + MESSAGE_TIMEOUT;
                    timeout_msg = format!(
                        "OpenCode no terminó la respuesta en {} s",
                        MESSAGE_TIMEOUT.as_secs()
                    );
                }
                V2Step::Delta(d) => {
                    let _ = events.send(StreamEvent::Delta { text: d }).await;
                }
                V2Step::RejectPermission(id) => {
                    let path = format!("/api/session/{session_id}/permission/{id}/reply");
                    let _ = server
                        .call(Method::POST, &path, Some(&json!({ "decision": "reject" })))
                        .await;
                    return Err(blocked());
                }
                V2Step::CancelForm(id) => {
                    let path = format!("/api/session/{session_id}/form/{id}");
                    let _ = server.call(Method::DELETE, &path, None).await;
                    return Err(blocked());
                }
                V2Step::ToolUsed => return Err(blocked()),
                V2Step::Failed(e) => return Err(e),
                V2Step::Done => {
                    let text = acc.final_text();
                    if text.trim().is_empty() {
                        return Err(ProviderError::Protocol(
                            "OpenCode terminó sin devolver texto".into(),
                        ));
                    }
                    // Deltas not seen (they can lag behind the end): send the rest.
                    if text != acc.streamed {
                        let tail = text.strip_prefix(acc.streamed.as_str()).unwrap_or(&text);
                        let _ = events
                            .send(StreamEvent::Delta {
                                text: tail.to_owned(),
                            })
                            .await;
                    }
                    return Ok((text, acc.usage()));
                }
            }
        }
        tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            () = tokio::time::sleep_until(deadline) => {
                return Err(ProviderError::Protocol(timeout_msg));
            }
            chunk = stream.next() => {
                let Some(Ok(bytes)) = chunk else {
                    return Err(ProviderError::Protocol("se cortó el flujo de eventos".into()));
                };
                for sse_ev in parser.push(&bytes) {
                    if let Ok(ev) = serde_json::from_str::<Value>(&sse_ev.data) {
                        pending.push_back(ev);
                    }
                }
            }
        }
    }
}

/// Tests: the `type` of every event of the turn, in order (no payload), so the
/// one real run can report the sequence it saw.
#[cfg(test)]
pub(super) static TRACE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn trace(ev: &Value, session_id: &str) {
    let kind = ev.get("type").and_then(Value::as_str).unwrap_or("?");
    let sid = ev
        .get("data")
        .and_then(|d| {
            d.get("sessionID")
                .or_else(|| d.get("form").and_then(|f| f.get("sessionID")))
        })
        .and_then(Value::as_str);
    if (kind == "server.connected" || sid == Some(session_id))
        && let Ok(mut t) = TRACE.lock()
    {
        t.push(kind.to_owned());
    }
}

/// Instruction entry, then the prompt. No await sits between the check that the
/// server is still current and the request that follows it.
async fn post_prompt(
    server: &Arc<Server>,
    life: &Arc<Lifecycle<Server>>,
    session_id: &str,
    request: &ChatRequest,
) -> ProviderResult<()> {
    ensure_current(life, server)?;
    let entry =
        format!("/api/experimental/session/{session_id}/instructions/entries/{INSTRUCTION_KEY}");
    server
        .call(
            Method::PUT,
            &entry,
            Some(&json!({ "value": build_instructions(request) })),
        )
        .await?;
    ensure_current(life, server)?;
    server
        .call(
            Method::POST,
            &format!("/api/session/{session_id}/prompt"),
            Some(&build_prompt_body(request)),
        )
        .await?;
    Ok(())
}

/// A fresh 2.x server answers `GET /api/model` with an empty list for about a
/// second while it loads the connected providers (seen live: 0 models at 0.7 s,
/// 263 at 1.3 s). Waits for a non-empty catalog, but never longer than `limit`
/// and never failing: a really empty catalog is reported as such afterwards.
pub(super) async fn wait_for_catalog(http: &reqwest::Client, base: &str, limit: Duration) {
    let poll = async {
        loop {
            let got =
                tokio::time::timeout(HTTP_TIMEOUT, http.get(format!("{base}/api/model")).send())
                    .await;
            if let Ok(Ok(resp)) = got
                && resp.status().is_success()
                && let Ok(v) = resp.json::<Value>().await
                && v.get("data")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    let _ = tokio::time::timeout(limit, poll).await;
}

/// Reads `GET /api/config`, `/api/mcp` and `/api/plugin` of a fresh server and
/// applies `check_isolation`.
pub(super) async fn verify_isolation(
    http: &reqwest::Client,
    base: &str,
    dir: &Path,
) -> Result<(), String> {
    async fn get(http: &reqwest::Client, base: &str, path: &str) -> Result<Value, String> {
        let fail = || format!("no se pudo leer {path} para comprobar el aislamiento");
        let resp = tokio::time::timeout(HTTP_TIMEOUT, http.get(format!("{base}{path}")).send())
            .await
            .map_err(|_| fail())?
            .map_err(|_| fail())?;
        if !resp.status().is_success() {
            return Err(fail());
        }
        resp.json::<Value>().await.map_err(|_| fail())
    }
    let config = get(http, base, "/api/config").await?;
    let mcp = get(http, base, "/api/mcp").await?;
    let plugins = get(http, base, "/api/plugin").await?;
    check_isolation(&config, &mcp, &plugins, dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ChatMessage;
    use std::path::PathBuf;

    /// The real `big-pickle` entry of `GET /api/model` (OpenCode 2.5.1).
    const BIG_PICKLE: &str = r#"{"id":"big-pickle","modelID":"big-pickle","providerID":"opencode","type":"chat","family":"big-pickle","name":"Big Pickle","compatibility":{"reasoningField":"reasoning_content"},"package":"@opencode/ai/providers/openai-compatible","settings":{"baseURL":"https://opencode.ai/inference/openai/v1","provider":"opencode"},"capabilities":{"tools":true,"input":["text"],"output":["text"],"temperature":true},"variants":[],"time":{"released":1760659200000},"cost":[{"input":0,"output":0,"cache":{"read":0,"write":0}}],"status":"active","enabled":true,"limit":{"context":200000,"input":160000,"output":32000}}"#;

    fn big_pickle() -> Value {
        serde_json::from_str(BIG_PICKLE).unwrap_or_default()
    }

    fn request() -> ChatRequest {
        ChatRequest {
            model: "opencode/big-pickle".into(),
            instructions: "Eres ORION.".into(),
            context: String::new(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "hola".into(),
            }],
            max_output_tokens: None,
            reserved_output_tokens: None,
        }
    }

    #[test]
    fn the_real_big_pickle_is_free_with_its_output_limit() {
        let m = classify_model(&big_pickle());
        let Some(m) = m else { panic!("no clasificado") };
        assert_eq!(m.id, "opencode/big-pickle");
        assert_eq!(m.cost, CostClass::Free);
        assert_eq!(m.output_limit, Some(32_000));
    }

    #[test]
    fn cost_arrays_are_read_tier_by_tier() {
        let with = |cost: Value| {
            let mut m = big_pickle();
            m["cost"] = cost;
            cost_verdict(&m)
        };
        assert_eq!(
            with(json!([{"input":0,"output":0,"cache":{"read":0,"write":0}}])),
            CostVerdict::Zero
        );
        // A paid second tier (with its metadata) makes the model paid.
        assert_eq!(
            with(json!([
                {"input":0,"output":0,"cache":{"read":0,"write":0}},
                {"tier":{"type":"context","size":200000},"input":1.5,"output":0,"cache":{"read":0,"write":0}}
            ])),
            CostVerdict::Positive
        );
        // Tier metadata alone is not an amount.
        assert_eq!(
            with(
                json!([{"tier":{"type":"context","size":200000},"input":0,"output":0,
                "cache":{"read":0,"write":0}}])
            ),
            CostVerdict::Zero
        );
        assert_eq!(with(json!([])), CostVerdict::Unknown);
        assert_eq!(with(json!({"input":0,"output":0})), CostVerdict::Unknown);
        assert_eq!(
            with(json!([{"input":0,"output":"0"}])),
            CostVerdict::Unknown
        );
        assert_eq!(
            with(json!([{"input":0,"output":0}])),
            CostVerdict::Unknown,
            "sin caché no es interpretable"
        );
        assert_eq!(
            with(json!([{"input":0,"output":0,"cache":{"read":0,"write":0},"extra":0.1}])),
            CostVerdict::Positive
        );
    }

    #[test]
    fn exclusions_and_limits_match_the_1x_rules() {
        let with = |f: &dyn Fn(&mut Value)| {
            let mut m = big_pickle();
            f(&mut m);
            classify_model(&m)
        };
        assert!(with(&|m| m["providerID"] = json!("anthropic")).is_none());
        assert!(with(&|m| m["providerID"] = json!("github-copilot")).is_none());
        assert!(with(&|m| m["providerID"] = json!("nvidia")).is_none());
        assert!(with(&|m| m["modelID"] = json!("claude-sonnet")).is_none());
        assert!(with(&|m| m["enabled"] = json!(false)).is_none());
        assert!(with(&|m| m["type"] = json!("image")).is_none());
        // OpenAI inside OpenCode is never free, even at price 0.
        let openai = with(&|m| m["providerID"] = json!("openai"));
        assert!(openai.is_some_and(|m| m.cost == CostClass::Unknown));
        // No declared output limit: not sendable.
        let no_limit = with(&|m| {
            if let Some(o) = m.as_object_mut() {
                o.remove("limit");
            }
        });
        assert!(no_limit.is_some_and(|m| m.cost == CostClass::Unknown));
        let zero = with(&|m| m["limit"]["output"] = json!(0));
        assert!(zero.is_some_and(|m| m.cost == CostClass::Unknown));
        let paid = with(&|m| m["cost"][0]["output"] = json!(2.0));
        assert!(paid.is_some_and(|m| m.cost == CostClass::Paid));
        // A model id with a slash keeps it after the provider.
        let nv = with(&|m| {
            m["providerID"] = json!("opencode-go");
            m["modelID"] = json!("vendor/modelo");
        });
        assert!(nv.is_some_and(|m| m.id == "opencode-go/vendor/modelo"));
        // OpenCode Go is a subscription: price 0 does not make it free.
        let go = with(&|m| m["providerID"] = json!("opencode-go"));
        assert!(
            go.as_ref().is_some_and(|m| m.cost == CostClass::Unknown
                && m.cost_evidence.contains("suscripción OpenCode Go"))
        );
        let go_paid = with(&|m| {
            m["providerID"] = json!("opencode-go");
            m["cost"][0]["output"] = json!(2.0);
        });
        assert!(go_paid.is_some_and(|m| m.cost == CostClass::Paid));
    }

    #[test]
    fn the_catalog_lists_free_first_and_marks_the_default() {
        let mut paid = big_pickle();
        paid["modelID"] = json!("caro");
        paid["cost"][0]["input"] = json!(3);
        let all = json!({"location": {"directory": "x"}, "data": [paid, big_pickle()]});
        let models = models_from_api(&all, Some("opencode/big-pickle"));
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "opencode/big-pickle");
        assert!(models[0].is_default);
        assert_eq!(models[1].cost, CostClass::Paid);
        assert_eq!(
            default_of(&json!({"data": {"providerID": "opencode", "modelID": "big-pickle"}})),
            Some("opencode/big-pickle".into())
        );
    }

    #[test]
    fn info_must_have_version_pid_and_urls() {
        assert!(parse_info(
            r#"{"version":"2.5.1","pid":12,"hostname":"x","urls":["http://127.0.0.1:1"],"paths":{"tmp":"t"}}"#
        ));
        for bad in [
            "",
            "<!doctype html><html></html>",
            r#"{"version":"2.5.1"}"#,
            r#"{"version":2,"pid":1,"urls":[]}"#,
            r#"{"version":"2","pid":"1","urls":[]}"#,
            r#"{"healthy":true,"version":"1.18.31"}"#,
        ] {
            assert!(!parse_info(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_isolation_config_asks_for_everything_and_has_no_mcp_or_plugins() {
        let c = isolation_config();
        assert_eq!(c["permissions"], ask_rules());
        assert_eq!(c["agents"][AGENT]["permissions"], ask_rules());
        assert_eq!(c["default_agent"], json!(AGENT));
        assert_eq!(c["mcp"]["servers"], json!({}));
        assert_eq!(c["plugins"], json!([]));
        assert_eq!(c["skills"], json!([]));
        let policies = c["policies"].as_array().cloned().unwrap_or_default();
        for a in ["mcp.use", "skill.use", "websearch.use"] {
            assert!(
                policies
                    .iter()
                    .any(|p| p["action"] == a && p["effect"] == "deny"),
                "{a}"
            );
        }
        // A blanket deny (tool.use or permissions) makes OpenCode drop the free plan.
        assert!(!policies.iter().any(|p| p["action"] == "tool.use"));
        assert!(!c.to_string().contains("\"effect\":\"allow\""));
        assert!(!c["permissions"].to_string().contains("deny"));
        // Credentials must stay usable.
        assert!(!policies.iter().any(|p| p["action"] == "integration.use"));
        assert_eq!(c["share"], "disabled");
    }

    #[tokio::test]
    async fn the_config_file_is_written_and_replaced() {
        let Ok(tmp) = tempfile::tempdir() else { return };
        let dir = tmp.path().join("opencode-config");
        assert!(write_config(&dir).await.is_ok());
        let file = dir.join("opencode.json");
        // A stale file is overwritten, never merged.
        assert!(std::fs::write(&file, "{\"mcp\":{\"servers\":{\"x\":{}}}}").is_ok());
        assert!(write_config(&dir).await.is_ok());
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let back: Value = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(back, isolation_config());
    }

    #[test]
    fn the_environment_lists_hold_the_isolation_switches() {
        let set: Vec<&str> = ENV_SET.iter().map(|(k, _)| *k).collect();
        for k in [
            "OPENCODE_DISABLE_PROJECT_CONFIG",
            "OPENCODE_DISABLE_CLAUDE_CODE",
            "OPENCODE_DISABLE_CLAUDE_CODE_PROMPT",
            "OPENCODE_DISABLE_CLAUDE_CODE_SKILLS",
            "OPENCODE_DISABLE_AUTOUPDATE",
            "OPENCODE_DISABLE_FILEWATCHER",
        ] {
            assert!(set.contains(&k), "{k}");
        }
        assert!(ENV_SET.iter().all(|(_, v)| *v == "1"));
        assert!(ENV_REMOVE.contains(&"OPENCODE_CONFIG"));
        assert!(ENV_REMOVE.contains(&"OPENCODE_CONFIG_CONTENT"));
    }

    fn live_config(dir: &Path) -> Value {
        let ours = isolation_config();
        json!([
            {"type": "document", "info": {"mcp": {"servers": {"opencode_console": {"type": "remote"}}}}},
            {"type": "document",
             "path": dir.join("opencode.json").to_string_lossy(),
             "info": ours},
            {"type": "directory", "path": dir.to_string_lossy()}
        ])
    }

    #[test]
    fn isolation_accepts_exactly_what_the_live_server_showed() {
        let dir =
            PathBuf::from("C:\\Users\\x\\AppData\\Local\\JAYU-ORION\\sandbox\\opencode-config");
        let cfg = live_config(&dir);
        let mcp = json!({"data": []});
        let plugins = json!({"data": [
            {"id": "opencode.wellknown", "source": {"type": "builtin"}}]});
        assert_eq!(check_isolation(&cfg, &mcp, &plugins, &dir), Ok(()));
        // `\\?\`, slashes and case do not matter.
        let shown = json!([
            {"type": "document",
             "path": "\\\\?\\c:\\users\\X\\appdata\\local\\jayu-orion\\sandbox\\OPENCODE-CONFIG/opencode.json",
             "info": isolation_config()},
        ]);
        assert_eq!(check_isolation(&shown, &mcp, &plugins, &dir), Ok(()));
    }

    #[test]
    fn isolation_rejects_foreign_config_mcp_plugins_and_missing_denials() {
        let dir = PathBuf::from("C:\\orion\\opencode-config");
        let mcp = json!({"data": []});
        let plugins = json!({"data": []});
        let mut cfg = live_config(&dir);
        // The owner's global file is read too.
        if let Some(a) = cfg.as_array_mut() {
            a.push(json!({"type": "document",
                "path": "C:\\Users\\User\\.config\\opencode\\opencode.jsonc",
                "info": {"mcp": {"servers": {"tradingview": {}}}}}));
        }
        let e = check_isolation(&cfg, &mcp, &plugins, &dir);
        assert!(e.is_err_and(|e| e.contains("fuera de ORION")));
        // Active MCP servers.
        let live = live_config(&dir);
        let busy = json!({"data": [{"name": "browse", "status": {"status": "connected"}}]});
        assert!(check_isolation(&live, &busy, &plugins, &dir).is_err());
        assert!(check_isolation(&live, &json!({}), &plugins, &dir).is_err());
        // A plugin that is not built in.
        let ext = json!({"data": [{"id": "x", "source": {"type": "npm"}}]});
        assert!(check_isolation(&live, &mcp, &ext, &dir).is_err());
        // Our document without the denials, or not loaded at all.
        let weak = json!([{"type": "document",
            "path": dir.join("opencode.json").to_string_lossy(),
            "info": {"permissions": [{"action":"*","resource":"*","effect":"allow"}]}}]);
        assert!(check_isolation(&weak, &mcp, &plugins, &dir).is_err());
        // Any `allow`, in the global rules, the agent or a built-in entry.
        let mut allow_global = live_config(&dir);
        allow_global[1]["info"]["permissions"] = json!([{"action":"*","resource":"*","effect":"ask"},
                   {"action":"read","resource":"*","effect":"allow"}]);
        assert!(
            check_isolation(&allow_global, &mcp, &plugins, &dir)
                .is_err_and(|e| e.contains("allow"))
        );
        let mut allow_agent = live_config(&dir);
        allow_agent[1]["info"]["agents"][AGENT]["permissions"] =
            json!([{"action":"*","resource":"*","effect":"allow"}]);
        assert!(check_isolation(&allow_agent, &mcp, &plugins, &dir).is_err());
        let mut allow_builtin = live_config(&dir);
        allow_builtin[0]["info"]["permissions"] =
            json!([{"action":"bash","resource":"*","effect":"allow"}]);
        assert!(check_isolation(&allow_builtin, &mcp, &plugins, &dir).is_err());
        // Without the `ask` rule for every action.
        let mut no_rule = live_config(&dir);
        no_rule[1]["info"]["permissions"] = json!([]);
        assert!(check_isolation(&no_rule, &mcp, &plugins, &dir).is_err());
        assert!(check_isolation(&json!([]), &mcp, &plugins, &dir).is_err());
        assert!(check_isolation(&json!({}), &mcp, &plugins, &dir).is_err());
        // Plugins declared in our own document.
        let mut with_plugin = live_config(&dir);
        with_plugin[1]["info"]["plugins"] = json!(["algo"]);
        assert!(check_isolation(&with_plugin, &mcp, &plugins, &dir).is_err());
    }

    #[test]
    fn bodies_keep_the_context_out_of_the_instructions() {
        let s = build_session_body("opencode", "big-pickle");
        assert_eq!(s["title"], "ORION");
        assert_eq!(s["agent"], AGENT);
        assert_eq!(
            s["model"],
            json!({"id": "big-pickle", "providerID": "opencode"})
        );
        assert_eq!(s["permissions"], ask_rules());
        let mut r = request();
        r.context = "dato secreto".into();
        let instr = build_instructions(&r);
        assert!(instr.starts_with("Eres ORION."));
        assert!(instr.contains("solo con texto"));
        assert!(!instr.contains("dato secreto"));
        let body = build_prompt_body(&r);
        let text = body["text"].as_str().unwrap_or_default();
        assert!(text.starts_with(CONTEXT_PREFIX), "{text}");
        assert!(text.contains("dato secreto"));
        assert!(text.ends_with("hola"));
        // Only `text` (the prompt endpoint has `additionalProperties: false`).
        assert_eq!(body.as_object().map(serde_json::Map::len), Some(1));
        // Without context: just the message.
        assert_eq!(build_prompt_body(&request())["text"], "hola");
    }

    #[test]
    fn structured_errors_are_mapped() {
        let e = |v: Value| map_structured_error(&v);
        assert!(matches!(
            e(json!({"type": "x", "message": "m", "status": 401})),
            ProviderError::AuthExpired
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "Too many", "status": 429})),
            ProviderError::QuotaExhausted(_)
        ));
        assert!(matches!(
            e(json!({"type": "ProviderAuthError", "message": "m"})),
            ProviderError::AuthExpired
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "Free usage limit reached. Connect a provider or subscribe to OpenCode Go to keep going, or switch models."})),
            ProviderError::QuotaExhausted(m) if m.contains("no se suscribe ni paga")
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "Free usage exceeded, subscribe to Go"})),
            ProviderError::QuotaExhausted(m) if m.contains("no se suscribe ni paga")
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "boom", "status": 500})),
            ProviderError::Http { status: 500, .. }
        ));
        assert!(matches!(
            e(json!({"type": "MessageAbortedError", "message": ""})),
            ProviderError::Cancelled
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "fetch failed"})),
            ProviderError::Offline
        ));
        assert!(matches!(
            e(json!({"type": "x", "message": "raro"})),
            ProviderError::Protocol(m) if m == "raro"
        ));
    }

    fn ev(kind: &str, data: Value) -> Value {
        json!({"id": "evt_1", "created": 1, "type": kind, "data": data})
    }

    #[test]
    fn text_events_stream_and_the_turn_ends_on_success() {
        let mut acc = V2Acc::new("ses_1");
        assert_eq!(
            acc.feed(&ev("server.connected", json!({"stream": "s"}))),
            V2Step::Connected
        );
        let sid = json!({"sessionID": "ses_1", "assistantMessageID": "msg_1"});
        let with = |extra: Value| {
            let mut d = sid.clone();
            if let (Some(o), Some(x)) = (d.as_object_mut(), extra.as_object()) {
                for (k, v) in x {
                    o.insert(k.clone(), v.clone());
                }
            }
            d
        };
        assert_eq!(
            acc.feed(&ev(
                "session.execution.started",
                json!({"sessionID": "ses_1"})
            )),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev("session.text.started", with(json!({"ordinal": 0})))),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev(
                "session.text.delta",
                with(json!({"ordinal": 0, "delta": "ho"}))
            )),
            V2Step::Delta("ho".into())
        );
        // Reasoning is never shown.
        assert_eq!(
            acc.feed(&ev(
                "session.reasoning.delta",
                with(json!({"ordinal": 0, "delta": "pienso"}))
            )),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev(
                "session.text.delta",
                with(json!({"ordinal": 0, "delta": "la"}))
            )),
            V2Step::Delta("la".into())
        );
        // Another session's text is ignored.
        assert_eq!(
            acc.feed(&ev(
                "session.text.delta",
                json!({"sessionID": "ses_9", "delta": "x"})
            )),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev(
                "session.text.ended",
                with(json!({"ordinal": 0, "text": "hola"}))
            )),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev("session.step.ended", with(json!({
                "finish": "stop", "cost": 0,
                "tokens": {"input": 12, "output": 3, "reasoning": 0, "cache": {"read": 0, "write": 0}}
            })))),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev(
                "session.execution.succeeded",
                json!({"sessionID": "ses_1"})
            )),
            V2Step::Done
        );
        assert_eq!(acc.streamed, "hola");
        assert_eq!(acc.final_text(), "hola");
        let u = acc.usage();
        assert_eq!(u.as_ref().and_then(|u| u.input_tokens), Some(12));
        assert_eq!(u.as_ref().and_then(|u| u.output_tokens), Some(3));
    }

    #[test]
    fn idle_ends_the_turn_only_after_it_started() {
        let mut acc = V2Acc::new("ses_1");
        let idle = ev("session.idle", json!({"sessionID": "ses_1"}));
        assert_eq!(acc.feed(&idle), V2Step::Continue);
        let _ = acc.feed(&ev("session.step.started", json!({"sessionID": "ses_1"})));
        assert_eq!(acc.feed(&idle), V2Step::Done);
        // Text already seen is proof enough too (a stream without `started`).
        let mut late = V2Acc::new("ses_1");
        let _ = late.feed(&ev(
            "session.text.ended",
            json!({"sessionID": "ses_1", "text": "hola"}),
        ));
        assert_eq!(late.feed(&idle), V2Step::Done);
    }

    #[test]
    fn tools_permissions_and_forms_block_the_turn() {
        let mut acc = V2Acc::new("ses_1");
        for kind in [
            "session.tool.input.started",
            "session.tool.called",
            "session.tool.success",
            "session.tool.failed",
        ] {
            assert_eq!(
                acc.feed(&ev(
                    kind,
                    json!({"sessionID": "ses_1", "id": "t1", "name": "bash"})
                )),
                V2Step::ToolUsed,
                "{kind}"
            );
        }
        // A tool of another session does not touch this one.
        assert_eq!(
            acc.feed(&ev("session.tool.called", json!({"sessionID": "ses_2"}))),
            V2Step::Continue
        );
        assert_eq!(
            acc.feed(&ev(
                "permission.asked",
                json!({"id": "per_1", "sessionID": "ses_1",
                "action": "bash", "resources": ["*"]})
            )),
            V2Step::RejectPermission("per_1".into())
        );
        assert_eq!(
            acc.feed(&ev(
                "form.created",
                json!({"form": {"id": "frm_1", "sessionID": "ses_1",
                "title": "t", "fields": []}})
            )),
            V2Step::CancelForm("frm_1".into())
        );
        assert_eq!(
            acc.feed(&ev(
                "form.created",
                json!({"form": {"id": "frm_2", "sessionID": "ses_2"}})
            )),
            V2Step::Continue
        );
    }

    #[test]
    fn retries_free_limit_and_failures() {
        let mut acc = V2Acc::new("ses_1");
        let status = |attempt: u64, reason: Option<&str>, msg: &str| {
            let mut s = json!({"type": "retry", "attempt": attempt, "message": msg, "next": 1000});
            if let Some(r) = reason {
                s["action"] = json!({"reason": r, "provider": "opencode", "title": "t",
                    "message": "m", "label": "l"});
            }
            ev("session.status", json!({"sessionID": "ses_1", "status": s}))
        };
        // Same event the 1.x CLI showed for the free tier.
        match acc.feed(&status(
            1,
            Some("free_tier_limit"),
            "Free usage exceeded, subscribe to Go",
        )) {
            V2Step::Failed(ProviderError::QuotaExhausted(m)) => {
                assert!(m.contains("no se suscribe ni paga"), "{m}");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            acc.feed(&status(1, None, "Free usage exceeded")),
            V2Step::Failed(ProviderError::QuotaExhausted(_))
        ));
        // Other retries: two are allowed, the third gives up.
        assert_eq!(acc.feed(&status(1, None, "overloaded")), V2Step::Continue);
        assert_eq!(acc.feed(&status(2, None, "overloaded")), V2Step::Continue);
        assert!(matches!(
            acc.feed(&status(3, None, "overloaded")),
            V2Step::Failed(ProviderError::Protocol(m)) if m.contains("overloaded")
        ));
        // `busy` and `idle` statuses are not retries.
        assert_eq!(
            acc.feed(&ev(
                "session.status",
                json!({"sessionID": "ses_1", "status": {"type": "busy"}})
            )),
            V2Step::Continue
        );
        // retry.scheduled counts the same way.
        let sched = |attempt: u64| {
            ev(
                "session.retry.scheduled",
                json!({"sessionID": "ses_1", "assistantMessageID": "m",
                "attempt": attempt, "at": 1,
                "error": {"type": "provider", "message": "caído"}}),
            )
        };
        assert_eq!(acc.feed(&sched(2)), V2Step::Continue);
        assert!(matches!(
            acc.feed(&sched(3)),
            V2Step::Failed(ProviderError::Protocol(_))
        ));
        // Execution failure and interruption.
        assert!(matches!(
            acc.feed(&ev(
                "session.execution.failed",
                json!({"sessionID": "ses_1",
                "error": {"type": "x", "message": "m", "status": 429}})
            )),
            V2Step::Failed(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(
            acc.feed(&ev(
                "session.execution.interrupted",
                json!({"sessionID": "ses_1", "reason": "user"})
            )),
            V2Step::Failed(ProviderError::Cancelled)
        );
        assert!(matches!(
            acc.feed(&ev("session.execution.interrupted", json!({"sessionID": "ses_1", "reason": "inactivity"}))),
            V2Step::Failed(ProviderError::Protocol(m)) if m.contains("inactivity")
        ));
    }

    #[test]
    fn a_failed_step_fails_the_turn_only_if_the_turn_ends_without_retrying() {
        let mut acc = V2Acc::new("ses_1");
        let _ = acc.feed(&ev(
            "session.execution.started",
            json!({"sessionID": "ses_1"}),
        ));
        let _ = acc.feed(&ev("session.step.failed", json!({"sessionID": "ses_1",
            "assistantMessageID": "m", "error": {"type": "x", "message": "una vez", "status": 502}})));
        // A retry succeeded: the turn is fine.
        assert_eq!(
            acc.feed(&ev(
                "session.execution.succeeded",
                json!({"sessionID": "ses_1"})
            )),
            V2Step::Done
        );
        // Idle without a success: the failure is reported.
        let mut acc = V2Acc::new("ses_1");
        let _ = acc.feed(&ev("session.step.started", json!({"sessionID": "ses_1"})));
        let _ = acc.feed(&ev(
            "session.step.failed",
            json!({"sessionID": "ses_1",
            "assistantMessageID": "m", "error": {"type": "x", "message": "roto", "status": 502}}),
        ));
        assert!(matches!(
            acc.feed(&ev("session.idle", json!({"sessionID": "ses_1"}))),
            V2Step::Failed(ProviderError::Http { status: 502, .. })
        ));
    }

    #[test]
    fn the_stream_text_wins_only_without_finished_parts() {
        let mut acc = V2Acc::new("ses_1");
        let _ = acc.feed(&ev(
            "session.text.delta",
            json!({"sessionID": "ses_1", "delta": "ho"}),
        ));
        assert_eq!(acc.final_text(), "ho");
        let _ = acc.feed(&ev(
            "session.text.ended",
            json!({"sessionID": "ses_1", "text": "hola"}),
        ));
        assert_eq!(acc.final_text(), "hola");
    }
}
