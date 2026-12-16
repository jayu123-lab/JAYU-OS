//! GPT through "Sign in with ChatGPT" (OAuth + PKCE), following the official
//! reference implementation: github.com/openai/sign-in-with-chatgpt-devkit,
//! `packages/local/src/oauth.ts` and `responses.ts` at commit
//! 0a36fefeb913055c8c7a1a29b63d82b96b2e841a.
//!
//! NO PROBADO con cuenta real: ningún inicio de sesión ni petición se hizo
//! contra OpenAI al escribir esto. Sí se comprobó contra el devkit y contra el
//! documento de descubrimiento real de `auth.openai.com` (nombres de campos,
//! scopes, parámetros). Las partes puras (PKCE, URL de autorización, callback,
//! análisis de tokens, SSE de `/v1/responses`) tienen pruebas unitarias.
//!
//! Decisiones:
//! - Endpoints (authorization, token, revocation) salen del descubrimiento y se
//!   validan contra el origen `https://auth.openai.com`; no están fijos.
//! - `ext_agent_host_id` NO se envía: en el devkit `sendHostId` es `false` por
//!   defecto ("solo para despliegues compatibles").
//! - El `id_token` llega por TLS directamente del endpoint de tokens; se
//!   comprueban `iss`, `aud`, `nonce`, `exp` y `sub`, pero no la firma (JWKS).
//! - Tokens y `client_id` solo se guardan con `SecretStore` (DPAPI en Windows).
//! - Sin cabeceras `openai-organization` / `openai-project`, sin redirecciones.
//! - El token se renueva bajo demanda (antes de enviar si le queda menos de un
//!   minuto), no con un temporizador.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use rand::RngCore;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::procs::{self, SseParser};
use crate::provider::{
    AuthState, ChatOutcome, ChatRequest, ConnectFlow, CostClass, ModelInfo, ProviderAdapter,
    ProviderError, ProviderId, ProviderResult, ProviderStatus, QuotaInfo, StreamEvent, Usage,
    UsageSource,
};
use crate::redact::redact;
use crate::secrets::SecretStore;

const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const REQUIRED_SCOPE: &str = "chatgpt.tokens.use.direct";
const CALLBACK_PATH: &str = "/auth/callback";
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
const AGENT_NAME: &str = "JAYU ORION AI HUB";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(180);
const REFRESH_MARGIN_SECS: i64 = 60;
const KEY_SESSION: &str = "session";
const KEY_CLIENT_ID: &str = "client_id";

const NOT_ELIGIBLE: &str = "La cuenta no autorizó el uso del plan (chatgpt.tokens.use.direct) o \
                            no es elegible (requiere Plus/Pro)";

// ------------------------------------------------------------ pure helpers

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn random_b64url(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

/// PKCE S256 challenge.
#[must_use]
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Endpoints from the OpenID discovery document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
}

fn same_origin(url: &str, issuer: &str) -> bool {
    match (Url::parse(url), Url::parse(issuer)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin() && a.scheme() == "https",
        _ => false,
    }
}

/// Validates the discovery document like the devkit does.
///
/// # Errors
/// Returns a message when the issuer or an endpoint does not match.
pub fn parse_discovery(doc: &Value, issuer: &str) -> Result<Discovery, String> {
    if doc.get("issuer").and_then(Value::as_str) != Some(issuer) {
        return Err("el emisor del descubrimiento no coincide".into());
    }
    let get = |k: &str| doc.get(k).and_then(Value::as_str);
    let auth = get("authorization_endpoint").ok_or("falta authorization_endpoint")?;
    let token = get("token_endpoint").ok_or("falta token_endpoint")?;
    if !same_origin(auth, issuer) || !same_origin(token, issuer) {
        return Err("un endpoint no pertenece al emisor".into());
    }
    let revocation = match get("revocation_endpoint") {
        Some(r) if same_origin(r, issuer) => Some(r.to_owned()),
        Some(_) => return Err("revocation_endpoint no pertenece al emisor".into()),
        None => None,
    };
    Ok(Discovery {
        authorization_endpoint: auth.to_owned(),
        token_endpoint: token.to_owned(),
        revocation_endpoint: revocation,
    })
}

/// Builds the authorization URL.
///
/// # Errors
/// Fails if the endpoint is not a valid URL.
pub fn build_authorize_url(
    disc: &Discovery,
    saved_client_id: Option<&str>,
    redirect_uri: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> Result<String, String> {
    let mut url =
        Url::parse(&disc.authorization_endpoint).map_err(|_| "URL de autorización no válida")?;
    {
        let mut q = url.query_pairs_mut();
        q.clear()
            .append_pair("client_id", saved_client_id.unwrap_or(DYNAMIC_CLIENT))
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", SCOPES)
            .append_pair("resource", RESOURCE)
            .append_pair("state", state)
            .append_pair("nonce", nonce)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", challenge);
        if saved_client_id.is_none() {
            q.append_pair("agent_name_hint", AGENT_NAME);
        }
    }
    Ok(url.into())
}

/// Tokens kept (encrypted) between runs. Never printed.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix seconds.
    pub expires_at: i64,
    pub scope: String,
    pub email: Option<String>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

impl Session {
    #[must_use]
    pub fn has_plan_scope(&self) -> bool {
        self.scope.split_whitespace().any(|s| s == REQUIRED_SCOPE)
    }
}

/// Reads a token endpoint response (authorization_code or refresh_token grant).
///
/// # Errors
/// `AuthFailed` when the response is incomplete or malformed.
pub fn parse_token_response(
    data: &Value,
    now: i64,
    previous: Option<&Session>,
) -> ProviderResult<Session> {
    let bad = |m: &str| ProviderError::AuthFailed(m.to_owned());
    let scope = data
        .get("scope")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| previous.map(|p| p.scope.clone()))
        .ok_or_else(|| bad("ChatGPT no confirmó los permisos concedidos"))?;
    let access = data
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("ChatGPT no devolvió credenciales"))?;
    let bearer = data
        .get("token_type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("bearer"));
    let expires_in = data
        .get("expires_in")
        .and_then(Value::as_f64)
        .filter(|e| e.is_finite() && *e > 0.0);
    let (true, Some(expires_in)) = (bearer, expires_in) else {
        return Err(bad("ChatGPT devolvió credenciales incompletas"));
    };
    let refresh = data
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .or_else(|| previous.and_then(|p| p.refresh_token.clone()));
    if scope.split_whitespace().any(|s| s == "offline_access") && refresh.is_none() {
        return Err(bad("ChatGPT no devolvió el token de renovación"));
    }
    #[allow(clippy::cast_possible_truncation)]
    let expires_at = now + expires_in as i64;
    Ok(Session {
        access_token: access.to_owned(),
        refresh_token: refresh,
        expires_at,
        scope,
        email: previous.and_then(|p| p.email.clone()),
    })
}

/// Checks the id_token claims and returns the email, if any. Signature is not
/// verified (see module docs).
///
/// # Errors
/// `AuthFailed` when a claim does not match.
pub fn verify_id_claims(
    id_token: &str,
    client_id: &str,
    nonce: Option<&str>,
    now: i64,
) -> ProviderResult<Option<String>> {
    let bad = || ProviderError::AuthFailed("no se pudo verificar la identidad de ChatGPT".into());
    let payload = id_token.split('.').nth(1).ok_or_else(bad)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| bad())?;
    let claims: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let iss_ok = claims.get("iss").and_then(Value::as_str) == Some(ISSUER);
    let aud_ok = match claims.get("aud") {
        Some(Value::String(a)) => a == client_id,
        Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(client_id)),
        _ => false,
    };
    let exp_ok = claims
        .get("exp")
        .and_then(Value::as_i64)
        .is_some_and(|e| e + 60 > now);
    let sub_ok = claims
        .get("sub")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let nonce_ok = nonce.is_none_or(|n| claims.get("nonce").and_then(Value::as_str) == Some(n));
    let azp_ok = claims
        .get("azp")
        .and_then(Value::as_str)
        .is_none_or(|a| a == client_id);
    if !(iss_ok && aud_ok && exp_ok && sub_ok && nonce_ok && azp_ok) {
        return Err(bad());
    }
    Ok(claims
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

// -------------------------------------------------------- callback listener

/// What the browser brought back.
#[derive(Debug, PartialEq, Eq)]
pub struct CallbackResult {
    pub code: String,
    pub client_id: String,
}

/// Decision for one HTTP request on the loopback listener.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackDecision {
    /// Wrong method/host/path: answer 404, keep waiting.
    NotFound,
    /// Wrong or repeated state: answer 400, keep waiting.
    BadState,
    /// A valid callback: answer with the "close this tab" page and finish.
    Finished(Result<CallbackResult, String>),
}

fn valid_client_id(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && id != DYNAMIC_CLIENT
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Pure validation of the raw request head (request line + headers).
#[must_use]
pub fn decide_callback(
    head: &str,
    port: u16,
    state: &str,
    saved_client_id: Option<&str>,
) -> CallbackDecision {
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let (Some("GET"), Some(target), Some(_version)) = (parts.next(), parts.next(), parts.next())
    else {
        return CallbackDecision::NotFound;
    };
    let host = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.trim().to_owned());
    if host.as_deref() != Some(&format!("127.0.0.1:{port}")) {
        return CallbackDecision::NotFound;
    }
    let Ok(url) = Url::parse(&format!("http://127.0.0.1:{port}{target}")) else {
        return CallbackDecision::NotFound;
    };
    if url.path() != CALLBACK_PATH {
        return CallbackDecision::NotFound;
    }
    let all = |k: &str| -> Vec<String> {
        url.query_pairs()
            .filter(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
            .collect()
    };
    let states = all("state");
    if states.len() != 1 || !constant_time_eq(states[0].as_bytes(), state.as_bytes()) {
        return CallbackDecision::BadState;
    }
    if let Some(err) = all("error").first() {
        let safe: String = err
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(60)
            .collect();
        return CallbackDecision::Finished(Err(format!(
            "ChatGPT rechazó el inicio de sesión ({safe})"
        )));
    }
    let codes = all("code");
    let returned = all("client_id");
    let registration_failed = || {
        CallbackDecision::Finished(Err(
            "ChatGPT no completó el registro de la app. Vuelve a intentarlo.".into(),
        ))
    };
    if codes.len() != 1 || returned.len() > 1 {
        return registration_failed();
    }
    let client_id = returned.first().map(String::as_str).or(saved_client_id);
    let Some(client_id) = client_id.filter(|c| valid_client_id(c)) else {
        return registration_failed();
    };
    if saved_client_id.is_some_and(|s| returned.first().is_some_and(|r| r != s)) {
        return registration_failed();
    }
    CallbackDecision::Finished(Ok(CallbackResult {
        code: codes[0].clone(),
        client_id: client_id.to_owned(),
    }))
}

const CALLBACK_SCRIPT: &str = "history.replaceState(null, \"\", \"/auth/complete\");";

fn http_response(status: u16, reason: &str, html: &str) -> String {
    let hash = STANDARD.encode(Sha256::digest(CALLBACK_SCRIPT.as_bytes()));
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'sha256-{hash}'; \
         style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    )
}

fn page(title: &str, text: &str, with_script: bool) -> String {
    let script = if with_script {
        format!("<script>{CALLBACK_SCRIPT}</script>")
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html lang=\"es\"><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font:17px system-ui;max-width:32rem;margin:18vh auto;padding:24px;\
         color:#202123}}h1{{font-size:26px}}</style><h1>{title}</h1><p>{text}</p>{script}</html>"
    )
}

async fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1_024);
    let mut chunk = [0u8; 1_024];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            buf.truncate(pos);
            return String::from_utf8(buf).ok();
        }
        if buf.len() > 16 * 1_024 {
            return None;
        }
    }
}

/// Waits for the browser callback. Answers unrelated requests with 404/400 and
/// keeps waiting; ends on the first valid callback, on timeout or on cancel.
///
/// # Errors
/// `Cancelled`, `AuthFailed` (timeout or provider error).
pub async fn wait_for_callback(
    listener: &TcpListener,
    state: &str,
    saved_client_id: Option<&str>,
    timeout: Duration,
    cancel: &CancellationToken,
) -> ProviderResult<CallbackResult> {
    let port = listener
        .local_addr()
        .map_err(|_| ProviderError::AuthFailed("el receptor local no está disponible".into()))?
        .port();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        let (mut stream, _) = tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            () = &mut deadline => {
                return Err(ProviderError::AuthFailed(
                    "se agotó el tiempo (5 min) esperando el inicio de sesión".into(),
                ));
            }
            accepted = listener.accept() => match accepted {
                Ok(a) => a,
                Err(_) => continue,
            },
        };
        let Some(head) = read_head(&mut stream).await else {
            continue;
        };
        let decision = decide_callback(&head, port, state, saved_client_id);
        let reply = match &decision {
            CallbackDecision::NotFound => http_response(404, "Not Found", "Not found"),
            CallbackDecision::BadState => http_response(
                400,
                "Bad Request",
                "Estado no válido. Vuelve a la pestaña donde iniciaste sesión.",
            ),
            CallbackDecision::Finished(Ok(_)) => http_response(
                200,
                "OK",
                &page(
                    "Vuelve a ORION",
                    "ORION terminará de comprobar tu conexión con ChatGPT. Puedes cerrar esta pestaña.",
                    true,
                ),
            ),
            CallbackDecision::Finished(Err(_)) => http_response(
                200,
                "OK",
                &page(
                    "No se pudo conectar",
                    "Vuelve a ORION e inténtalo de nuevo.",
                    false,
                ),
            ),
        };
        let _ = stream.write_all(reply.as_bytes()).await;
        let _ = stream.shutdown().await;
        if let CallbackDecision::Finished(result) = decision {
            return result.map_err(ProviderError::AuthFailed);
        }
    }
}

// ------------------------------------------------------- /v1/responses

/// Request body for `POST /v1/responses`.
#[must_use]
pub fn build_responses_body(request: &ChatRequest) -> Value {
    let mut instructions = request.instructions.clone();
    if !request.context.trim().is_empty() {
        instructions.push_str("\n\n");
        instructions.push_str(&request.context);
    }
    let input: Vec<Value> = request
        .messages
        .iter()
        .map(|m| {
            // The API accepts user / assistant / developer; "system" becomes developer.
            let role = match m.role.as_str() {
                "assistant" => "assistant",
                "system" | "developer" => "developer",
                _ => "user",
            };
            json!({ "role": role, "content": m.content })
        })
        .collect();
    let mut body = json!({
        "model": request.model,
        "instructions": instructions,
        "input": input,
        "store": false,
        "stream": true,
    });
    if let Some(max) = request.max_output_tokens {
        body["max_output_tokens"] = json!(max);
    }
    body
}

/// What to do after one SSE event of the Responses API.
#[derive(Debug)]
pub enum RStep {
    Continue,
    Delta(String),
    Completed(Option<Usage>),
    Failed(ProviderError),
}

fn map_code(code: &str, message: &str) -> ProviderError {
    let c = code.to_lowercase();
    let msg = redact(&message.chars().take(300).collect::<String>());
    if c.contains("quota")
        || c.contains("rate_limit")
        || c.contains("usage_limit")
        || c.contains("limit_exceeded")
    {
        ProviderError::QuotaExhausted(msg)
    } else if c.contains("token_expired")
        || c.contains("invalid_token")
        || c.contains("invalid_api_key")
        || c.contains("unauthorized")
    {
        ProviderError::AuthExpired
    } else {
        ProviderError::Protocol(if msg.is_empty() { redact(code) } else { msg })
    }
}

#[must_use]
pub fn feed_response_event(ev: &Value) -> RStep {
    match ev.get("type").and_then(Value::as_str).unwrap_or("") {
        "response.output_text.delta" => match ev.get("delta").and_then(Value::as_str) {
            Some(d) if !d.is_empty() => RStep::Delta(d.to_owned()),
            _ => RStep::Continue,
        },
        "response.completed" => {
            let usage = ev
                .get("response")
                .and_then(|r| r.get("usage"))
                .filter(|u| u.is_object())
                .map(|u| Usage {
                    input_tokens: u.get("input_tokens").and_then(Value::as_u64),
                    output_tokens: u.get("output_tokens").and_then(Value::as_u64),
                    source: UsageSource::Official,
                });
            RStep::Completed(usage)
        }
        "response.failed" => {
            let err = ev.get("response").and_then(|r| r.get("error"));
            let code = err
                .and_then(|e| e.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = err
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("");
            RStep::Failed(map_code(code, msg))
        }
        "error" => {
            let code = ev.get("code").and_then(Value::as_str).unwrap_or("");
            let msg = ev.get("message").and_then(Value::as_str).unwrap_or("");
            RStep::Failed(map_code(code, msg))
        }
        "response.incomplete" => {
            let reason = ev
                .get("response")
                .and_then(|r| r.get("incomplete_details"))
                .and_then(|d| d.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("desconocido");
            RStep::Failed(ProviderError::Incomplete(format!(
                "ChatGPT paró antes de terminar (motivo: {})",
                redact(reason)
            )))
        }
        _ => RStep::Continue,
    }
}

/// Maps a non-2xx HTTP answer from `/v1/responses`.
#[must_use]
pub fn map_http_error(status: u16, body: &str) -> ProviderError {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let err = parsed.as_ref().and_then(|v| v.get("error"));
    let message = err
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let short = redact(&message.chars().take(300).collect::<String>());
    match status {
        401 => ProviderError::AuthExpired,
        403 => ProviderError::AuthFailed(if short.is_empty() {
            "acceso denegado".into()
        } else {
            short
        }),
        429 => ProviderError::QuotaExhausted(if short.is_empty() {
            "Has alcanzado el límite de uso de tu plan de ChatGPT. Espera a que se reinicie.".into()
        } else {
            short
        }),
        300..=399 => {
            ProviderError::Protocol("ChatGPT respondió con una redirección; se rechaza".into())
        }
        _ => ProviderError::Http {
            status,
            message: short,
        },
    }
}

/// Official rate-limit headers, when the API sends them.
#[must_use]
pub fn quota_from_headers(headers: &reqwest::header::HeaderMap) -> Option<QuotaInfo> {
    let get =
        |k: &str| -> Option<f64> { headers.get(k)?.to_str().ok()?.trim().parse::<f64>().ok() };
    let (label, limit, remaining) = if let (Some(l), Some(r)) = (
        get("x-ratelimit-limit-tokens"),
        get("x-ratelimit-remaining-tokens"),
    ) {
        ("tokens", l, r)
    } else if let (Some(l), Some(r)) = (
        get("x-ratelimit-limit-requests"),
        get("x-ratelimit-remaining-requests"),
    ) {
        ("peticiones", l, r)
    } else {
        return None;
    };
    if limit <= 0.0 {
        return None;
    }
    let used = ((limit - remaining) / limit * 100.0).clamp(0.0, 100.0);
    Some(QuotaInfo {
        source: UsageSource::Official,
        summary: format!("{remaining:.0} de {limit:.0} {label} restantes (cabeceras de OpenAI)"),
        used_percent: Some(used),
        resets_at: None,
        exhausted: remaining <= 0.0,
    })
}

// ---------------------------------------------------------------- adapter

#[derive(Clone)]
enum LoginPhase {
    Idle,
    Pending(CancellationToken),
    Failed(String),
    Blocked(String),
}

type Opener = Arc<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>;

struct Inner {
    secrets: Arc<dyn SecretStore>,
    http: reqwest::Client,
    models: Vec<(String, String)>,
    opener: Opener,
    phase: StdMutex<LoginPhase>,
    /// Serialises refreshes so a rotated refresh token is never used twice.
    refresh_lock: Mutex<()>,
    last_quota: StdMutex<Option<QuotaInfo>>,
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn net_error(e: &reqwest::Error) -> ProviderError {
    if e.is_connect() || e.is_timeout() || e.is_request() {
        ProviderError::Offline
    } else {
        ProviderError::Protocol("error de red al hablar con ChatGPT".into())
    }
}

impl Inner {
    fn load_session(&self) -> Option<Session> {
        let raw = self.secrets.get(ProviderId::OpenAiGpt, KEY_SESSION)?;
        serde_json::from_slice(&raw).ok()
    }

    fn save_session(&self, s: &Session) -> ProviderResult<()> {
        let raw = serde_json::to_vec(s)
            .map_err(|_| ProviderError::Protocol("no se pudo guardar la sesión".into()))?;
        self.secrets
            .set(ProviderId::OpenAiGpt, KEY_SESSION, &raw)
            .map_err(|e| ProviderError::Protocol(redact(&e.to_string())))
    }

    fn saved_client_id(&self) -> Option<String> {
        let raw = self.secrets.get(ProviderId::OpenAiGpt, KEY_CLIENT_ID)?;
        String::from_utf8(raw).ok().filter(|c| valid_client_id(c))
    }

    async fn discovery(&self) -> ProviderResult<Discovery> {
        let resp = self
            .http
            .get(format!("{ISSUER}/.well-known/openid-configuration"))
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| net_error(&e))?;
        if !resp.status().is_success() {
            return Err(ProviderError::Protocol(
                "no se pudo leer la configuración de inicio de sesión".into(),
            ));
        }
        let doc: Value = resp.json().await.map_err(|_| {
            ProviderError::Protocol("configuración de inicio de sesión no válida".into())
        })?;
        parse_discovery(&doc, ISSUER).map_err(ProviderError::Protocol)
    }

    async fn token_request(
        &self,
        disc: &Discovery,
        form: &[(&str, &str)],
    ) -> ProviderResult<Value> {
        let resp = self
            .http
            .post(&disc.token_endpoint)
            .header("accept", "application/json")
            .form(form)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| net_error(&e))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| net_error(&e))?;
        let data: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !status.is_success() {
            let code = data.get("error").and_then(Value::as_str).unwrap_or("");
            return Err(if code == "invalid_grant" || status.as_u16() == 401 {
                ProviderError::AuthExpired
            } else if status.is_server_error() {
                ProviderError::Http {
                    status: status.as_u16(),
                    message: "error del servidor de inicio de sesión".into(),
                }
            } else {
                ProviderError::AuthFailed(format!(
                    "ChatGPT rechazó la petición ({})",
                    redact(&code.chars().take(40).collect::<String>())
                ))
            });
        }
        if data.is_object() {
            Ok(data)
        } else {
            Err(ProviderError::AuthFailed(
                "respuesta de tokens no válida".into(),
            ))
        }
    }

    async fn revoke(&self, disc: &Discovery, session: &Session, client_id: &str) -> bool {
        let (Some(endpoint), Some(token)) = (&disc.revocation_endpoint, &session.refresh_token)
        else {
            return false;
        };
        for attempt in 0..2 {
            let sent = self
                .http
                .post(endpoint)
                .form(&[
                    ("token", token.as_str()),
                    ("token_type_hint", "refresh_token"),
                    ("client_id", client_id),
                ])
                .timeout(Duration::from_secs(10))
                .send()
                .await;
            match sent {
                Ok(r) if r.status().as_u16() == 200 => return true,
                Ok(r) if r.status().is_server_error() && attempt == 0 => {}
                Err(_) if attempt == 0 => {}
                _ => return false,
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        false
    }

    /// A valid access token, refreshing it first when it is about to expire.
    async fn access_token(&self, force_refresh: bool) -> ProviderResult<String> {
        let _guard = self.refresh_lock.lock().await;
        let session = self.load_session().ok_or(ProviderError::NotConnected)?;
        if !session.has_plan_scope() {
            return Err(ProviderError::Blocked(NOT_ELIGIBLE.into()));
        }
        if !force_refresh && session.expires_at - REFRESH_MARGIN_SECS > now_secs() {
            return Ok(session.access_token);
        }
        let refresh = session
            .refresh_token
            .clone()
            .ok_or(ProviderError::AuthExpired)?;
        let client_id = self.saved_client_id().ok_or(ProviderError::AuthExpired)?;
        let disc = self.discovery().await?;
        let data = self
            .token_request(
                &disc,
                &[
                    ("grant_type", "refresh_token"),
                    ("client_id", &client_id),
                    ("refresh_token", &refresh),
                    ("resource", RESOURCE),
                ],
            )
            .await
            .inspect_err(|e| {
                if matches!(e, ProviderError::AuthExpired) {
                    // The refresh token is no longer valid: forget the session.
                    let _ = self.secrets.delete(ProviderId::OpenAiGpt, KEY_SESSION);
                }
            })?;
        let fresh = parse_token_response(&data, now_secs(), Some(&session))?;
        if !fresh.has_plan_scope() {
            return Err(ProviderError::Blocked(NOT_ELIGIBLE.into()));
        }
        self.save_session(&fresh)?;
        Ok(fresh.access_token)
    }

    async fn finish_login(
        &self,
        disc: &Discovery,
        cb: CallbackResult,
        redirect_uri: &str,
        verifier: &str,
        nonce: &str,
    ) -> ProviderResult<()> {
        // Keep the issued client id before the one-time code is spent.
        self.secrets
            .set(
                ProviderId::OpenAiGpt,
                KEY_CLIENT_ID,
                cb.client_id.as_bytes(),
            )
            .map_err(|e| ProviderError::Protocol(redact(&e.to_string())))?;
        let data = self
            .token_request(
                disc,
                &[
                    ("grant_type", "authorization_code"),
                    ("client_id", &cb.client_id),
                    ("code", &cb.code),
                    ("code_verifier", verifier),
                    ("redirect_uri", redirect_uri),
                    ("resource", RESOURCE),
                ],
            )
            .await?;
        let id_token = data
            .get("id_token")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ProviderError::AuthFailed("ChatGPT no devolvió una identidad verificable".into())
            })?;
        let email = verify_id_claims(id_token, &cb.client_id, Some(nonce), now_secs())?;
        let mut session = parse_token_response(&data, now_secs(), None)?;
        session.email = email;
        if !session.has_plan_scope() {
            // Not eligible: do not keep these tokens.
            let _ = self.revoke(disc, &session, &cb.client_id).await;
            return Err(ProviderError::Blocked(NOT_ELIGIBLE.into()));
        }
        self.save_session(&session)
    }

    fn cancel_pending(&self) {
        let mut phase = lock(&self.phase);
        if let LoginPhase::Pending(t) = &*phase {
            t.cancel();
        }
        *phase = LoginPhase::Idle;
    }
}

/// GPT with the user's ChatGPT plan. NO PROBADO con cuenta real.
pub struct GptAdapter {
    inner: Arc<Inner>,
}

impl GptAdapter {
    /// `secrets` should be a `DpapiStore`. Models default to a short fixed list.
    #[must_use]
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self::with_models(secrets, default_models())
    }

    #[must_use]
    pub fn with_models(secrets: Arc<dyn SecretStore>, models: Vec<(String, String)>) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(Inner {
                secrets,
                http,
                models,
                opener: Arc::new(procs::open_in_browser),
                phase: StdMutex::new(LoginPhase::Idle),
                refresh_lock: Mutex::new(()),
                last_quota: StdMutex::new(None),
            }),
        }
    }

    /// Replaces the browser opener (tests).
    #[must_use]
    pub fn with_opener(mut self, opener: Opener) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.opener = opener;
        }
        self
    }
}

#[must_use]
pub fn default_models() -> Vec<(String, String)> {
    vec![
        ("gpt-5.6".into(), "GPT-5.6".into()),
        ("gpt-5.5".into(), "GPT-5.5".into()),
        ("gpt-5.4-mini".into(), "GPT-5.4 mini".into()),
    ]
}

#[async_trait]
impl ProviderAdapter for GptAdapter {
    fn id(&self) -> ProviderId {
        ProviderId::OpenAiGpt
    }

    async fn status(&self) -> ProviderStatus {
        let inner = &self.inner;
        let auth = match inner.load_session() {
            Some(s) if s.has_plan_scope() => AuthState::Connected {
                account: s.email.clone(),
                plan: Some("plan de ChatGPT".into()),
            },
            Some(_) => AuthState::Blocked {
                reason: NOT_ELIGIBLE.into(),
            },
            None => match &*lock(&inner.phase) {
                LoginPhase::Pending(_) => AuthState::Pending {
                    detail: "Esperando que termines el inicio de sesión en el navegador".into(),
                },
                LoginPhase::Failed(r) => AuthState::Unknown { reason: r.clone() },
                LoginPhase::Blocked(r) => AuthState::Blocked { reason: r.clone() },
                LoginPhase::Idle => AuthState::NotConnected,
            },
        };
        ProviderStatus {
            provider: self.id(),
            auth,
            detail: Some("Sign in with ChatGPT (no probado con cuenta real)".into()),
        }
    }

    async fn connect(&self) -> ProviderResult<ConnectFlow> {
        let inner = self.inner.clone();
        if inner.load_session().is_some_and(|s| s.has_plan_scope()) {
            return Ok(ConnectFlow::AlreadyConnected);
        }
        inner.cancel_pending();
        let disc = inner.discovery().await?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| {
            ProviderError::Protocol("no se pudo abrir el receptor local de inicio de sesión".into())
        })?;
        let port = listener
            .local_addr()
            .map_err(|_| ProviderError::Protocol("receptor local sin puerto".into()))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let state = random_b64url(32);
        let nonce = random_b64url(32);
        let verifier = random_b64url(32);
        let saved = inner.saved_client_id();
        let url = build_authorize_url(
            &disc,
            saved.as_deref(),
            &redirect_uri,
            &state,
            &nonce,
            &pkce_challenge(&verifier),
        )
        .map_err(ProviderError::Protocol)?;
        (inner.opener)(&url)
            .map_err(|e| ProviderError::Protocol(format!("no se pudo abrir el navegador: {e}")))?;

        let cancel = CancellationToken::new();
        *lock(&inner.phase) = LoginPhase::Pending(cancel.clone());
        let task_inner = inner.clone();
        tokio::spawn(async move {
            let outcome = async {
                let cb =
                    wait_for_callback(&listener, &state, saved.as_deref(), LOGIN_TIMEOUT, &cancel)
                        .await?;
                drop(listener);
                task_inner
                    .finish_login(&disc, cb, &redirect_uri, &verifier, &nonce)
                    .await
            }
            .await;
            let mut phase = lock(&task_inner.phase);
            // Only touch the phase if this login is still the current one.
            if !matches!(&*phase, LoginPhase::Pending(t) if !t.is_cancelled()) {
                return;
            }
            *phase = match outcome {
                Ok(()) => LoginPhase::Idle,
                Err(ProviderError::Blocked(r)) => LoginPhase::Blocked(r),
                Err(ProviderError::Cancelled) => LoginPhase::Idle,
                Err(e) => LoginPhase::Failed(e.to_string()),
            };
        });
        Ok(ConnectFlow::BrowserOpened { url: Some(url) })
    }

    async fn disconnect(&self) -> ProviderResult<()> {
        let inner = &self.inner;
        inner.cancel_pending();
        let _guard = inner.refresh_lock.lock().await;
        let session = inner.load_session();
        let client_id = inner.saved_client_id();
        // Remove local credentials first: they must not survive a failed revoke.
        let _ = inner.secrets.delete(ProviderId::OpenAiGpt, KEY_SESSION);
        *lock(&inner.last_quota) = None;
        let (Some(session), Some(client_id)) = (session, client_id) else {
            return Ok(());
        };
        if session.refresh_token.is_none() {
            return Ok(());
        }
        let revoked = match inner.discovery().await {
            Ok(disc) => inner.revoke(&disc, &session, &client_id).await,
            Err(_) => false,
        };
        if revoked {
            Ok(())
        } else {
            Err(ProviderError::Incomplete(
                "Se borraron las credenciales locales, pero no se pudo confirmar la desconexión \
                 en ChatGPT. Desconecta ORION en Ajustes de ChatGPT."
                    .into(),
            ))
        }
    }

    async fn models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let session = self
            .inner
            .load_session()
            .ok_or(ProviderError::NotConnected)?;
        if !session.has_plan_scope() {
            return Err(ProviderError::Blocked(NOT_ELIGIBLE.into()));
        }
        Ok(self
            .inner
            .models
            .iter()
            .enumerate()
            .map(|(i, (id, name))| ModelInfo {
                id: id.clone(),
                display_name: name.clone(),
                cost: CostClass::PlanIncluded,
                cost_evidence: "uso del plan ChatGPT vía chatgpt.tokens.use.direct (lista de modelos fija de ORION)".into(),
                is_default: i == 0,
            })
            .collect())
    }

    async fn quota(&self) -> QuotaInfo {
        lock(&self.inner.last_quota)
            .clone()
            .unwrap_or_else(QuotaInfo::unknown)
    }

    async fn send(
        &self,
        request: ChatRequest,
        events: mpsc::Sender<StreamEvent>,
        cancel: CancellationToken,
    ) -> ProviderResult<ChatOutcome> {
        let inner = &self.inner;
        let body = build_responses_body(&request);
        let mut force_refresh = false;
        let response = loop {
            let token = tokio::select! {
                t = inner.access_token(force_refresh) => t?,
                () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            };
            let sent = inner
                .http
                .post(RESPONSES_URL)
                .bearer_auth(&token)
                .header("accept", "text/event-stream")
                .json(&body)
                .send();
            let resp = tokio::select! {
                r = sent => r.map_err(|e| net_error(&e))?,
                () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            };
            if resp.status().as_u16() == 401 && !force_refresh {
                force_refresh = true;
                continue;
            }
            break resp;
        };
        let status = response.status();
        if let Some(q) = quota_from_headers(response.headers()) {
            *lock(&inner.last_quota) = Some(q);
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(map_http_error(status.as_u16(), &text));
        }

        let mut stream = response.bytes_stream();
        let mut parser = SseParser::default();
        let mut text = String::new();
        let deadline = tokio::time::sleep(SEND_TIMEOUT);
        tokio::pin!(deadline);
        let usage = 'read: loop {
            let chunk = tokio::select! {
                () = cancel.cancelled() => return Err(ProviderError::Cancelled),
                () = &mut deadline => {
                    return Err(ProviderError::Incomplete("ChatGPT tardó demasiado en responder".into()));
                }
                c = stream.next() => c,
            };
            let Some(chunk) = chunk else {
                return Err(ProviderError::Incomplete(
                    "La respuesta se cortó antes de terminar. Puedes conservar el texto parcial o reintentar.".into(),
                ));
            };
            let bytes = chunk.map_err(|e| {
                if e.is_timeout() || e.is_connect() {
                    ProviderError::Offline
                } else {
                    ProviderError::Incomplete("Se interrumpió la conexión con ChatGPT.".into())
                }
            })?;
            for sse in parser.push(&bytes) {
                if sse.data == "[DONE]" {
                    continue;
                }
                let Ok(ev) = serde_json::from_str::<Value>(&sse.data) else {
                    continue;
                };
                match feed_response_event(&ev) {
                    RStep::Continue => {}
                    RStep::Delta(d) => {
                        if text.len() + d.len() > 16 * 1024 * 1024 {
                            return Err(ProviderError::Incomplete(
                                "La respuesta es demasiado grande.".into(),
                            ));
                        }
                        text.push_str(&d);
                        let _ = events.send(StreamEvent::Delta { text: d }).await;
                    }
                    RStep::Completed(u) => break 'read u,
                    RStep::Failed(e) => return Err(e),
                }
            }
        };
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
        // No child process here; only stop a pending browser login.
        self.inner.cancel_pending();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ChatMessage;
    use crate::secrets::MemoryStore;

    fn req() -> ChatRequest {
        ChatRequest {
            model: "gpt-5.6".into(),
            instructions: "Eres ORION.".into(),
            context: "CTX".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: "s".into(),
                },
                ChatMessage {
                    role: "user".into(),
                    content: "hola".into(),
                },
            ],
            max_output_tokens: Some(500),
        }
    }

    fn discovery_doc() -> Value {
        json!({
            "issuer": "https://auth.openai.com",
            "authorization_endpoint": "https://auth.openai.com/api/accounts/authorize",
            "token_endpoint": "https://auth.openai.com/api/accounts/oauth/token",
            "revocation_endpoint": "https://auth.openai.com/api/accounts/oauth/revoke",
        })
    }

    #[test]
    fn pkce_matches_rfc7636_vector() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(random_b64url(32).len(), 43);
    }

    #[test]
    fn discovery_is_validated() {
        assert!(parse_discovery(&discovery_doc(), ISSUER).is_ok());
        let mut other_issuer = discovery_doc();
        other_issuer["issuer"] = json!("https://evil.example");
        assert!(parse_discovery(&other_issuer, ISSUER).is_err());
        let mut evil_token = discovery_doc();
        evil_token["token_endpoint"] = json!("https://evil.example/token");
        assert!(parse_discovery(&evil_token, ISSUER).is_err());
        let mut http = discovery_doc();
        http["authorization_endpoint"] = json!("http://auth.openai.com/authorize");
        assert!(parse_discovery(&http, ISSUER).is_err());
        let mut no_rev = discovery_doc();
        no_rev
            .as_object_mut()
            .map(|o| o.remove("revocation_endpoint"));
        assert_eq!(
            parse_discovery(&no_rev, ISSUER).map(|d| d.revocation_endpoint),
            Ok(None)
        );
    }

    #[test]
    fn authorize_url_has_every_parameter() {
        let Ok(disc) = parse_discovery(&discovery_doc(), ISSUER) else {
            panic!("disc")
        };
        let Ok(u) = build_authorize_url(
            &disc,
            None,
            "http://127.0.0.1:5555/auth/callback",
            "ST",
            "NO",
            "CH",
        ) else {
            panic!("url")
        };
        let url = Url::parse(&u).unwrap_or_else(|_| panic!("parse"));
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], DYNAMIC_CLIENT);
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555/auth/callback");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["resource"], RESOURCE);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["agent_name_hint"], AGENT_NAME);
        assert!(!q.contains_key("ext_agent_host_id"));
        let Ok(u2) = build_authorize_url(
            &disc,
            Some("client_abc"),
            "http://127.0.0.1:1/auth/callback",
            "S",
            "N",
            "C",
        ) else {
            panic!("url")
        };
        assert!(u2.contains("client_id=client_abc") && !u2.contains("agent_name_hint"));
    }

    #[test]
    fn token_response_requires_scope_and_refresh() {
        let ok = json!({"access_token":"AT","token_type":"Bearer","expires_in":3600,
            "refresh_token":"RT","scope":"openid offline_access chatgpt.tokens.use.direct"});
        let Ok(s) = parse_token_response(&ok, 1_000, None) else {
            panic!("session")
        };
        assert_eq!(s.expires_at, 4_600);
        assert!(s.has_plan_scope());
        assert!(!format!("{s:?}").contains("AT\"") && format!("{s:?}").contains("REDACTED"));

        let no_scope = json!({"access_token":"AT","token_type":"Bearer","expires_in":3600,"refresh_token":"RT"});
        assert!(parse_token_response(&no_scope, 0, None).is_err());
        // Refresh may omit scope and refresh_token: previous values are kept.
        let refreshed = json!({"access_token":"AT2","token_type":"bearer","expires_in":60});
        let Ok(r) = parse_token_response(&refreshed, 10, Some(&s)) else {
            panic!("refresh")
        };
        assert_eq!(r.refresh_token.as_deref(), Some("RT"));
        assert!(r.has_plan_scope());
        let no_refresh = json!({"access_token":"A","token_type":"Bearer","expires_in":5,"scope":"offline_access"});
        assert!(parse_token_response(&no_refresh, 0, None).is_err());
        let bad_type =
            json!({"access_token":"A","token_type":"mac","expires_in":5,"scope":"openid"});
        assert!(parse_token_response(&bad_type, 0, None).is_err());
    }

    #[test]
    fn scope_without_plan_is_not_eligible() {
        let s = Session {
            access_token: "a".into(),
            refresh_token: Some("r".into()),
            expires_at: 0,
            scope: "openid profile email offline_access resource.invoke".into(),
            email: None,
        };
        assert!(!s.has_plan_scope());
    }

    fn jwt(claims: &Value) -> String {
        format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    #[test]
    fn id_token_claims() {
        let good = jwt(
            &json!({"iss":ISSUER,"aud":"cid","exp":2_000,"sub":"u","nonce":"n","email":"a@b.c"}),
        );
        assert_eq!(
            verify_id_claims(&good, "cid", Some("n"), 1_000)
                .ok()
                .flatten()
                .as_deref(),
            Some("a@b.c")
        );
        assert!(verify_id_claims(&good, "other", Some("n"), 1_000).is_err());
        assert!(verify_id_claims(&good, "cid", Some("x"), 1_000).is_err());
        assert!(verify_id_claims(&good, "cid", Some("n"), 5_000).is_err());
        let wrong_iss =
            jwt(&json!({"iss":"https://x","aud":"cid","exp":2_000,"sub":"u","nonce":"n"}));
        assert!(verify_id_claims(&wrong_iss, "cid", Some("n"), 1_000).is_err());
        assert!(verify_id_claims("nonsense", "cid", None, 0).is_err());
    }

    fn head(target: &str, host: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: x")
    }

    #[test]
    fn callback_decisions() {
        let h = head(
            "/auth/callback?code=C1&state=ST&client_id=cid_1",
            "127.0.0.1:5000",
        );
        assert_eq!(
            decide_callback(&h, 5000, "ST", None),
            CallbackDecision::Finished(Ok(CallbackResult {
                code: "C1".into(),
                client_id: "cid_1".into()
            }))
        );
        assert_eq!(
            decide_callback(
                &head("/auth/callback?code=C1&state=BAD", "127.0.0.1:5000"),
                5000,
                "ST",
                None
            ),
            CallbackDecision::BadState
        );
        assert_eq!(
            decide_callback(
                &head("/auth/callback?code=C1", "127.0.0.1:5000"),
                5000,
                "ST",
                None
            ),
            CallbackDecision::BadState
        );
        assert_eq!(
            decide_callback(
                &head("/auth/callback?code=C1&state=ST&state=ST", "127.0.0.1:5000"),
                5000,
                "ST",
                None
            ),
            CallbackDecision::BadState
        );
        assert_eq!(
            decide_callback(&head("/other?state=ST", "127.0.0.1:5000"), 5000, "ST", None),
            CallbackDecision::NotFound
        );
        assert_eq!(
            decide_callback(
                &head("/auth/callback?state=ST&code=C", "evil.example"),
                5000,
                "ST",
                Some("cid_1")
            ),
            CallbackDecision::NotFound
        );
        assert_eq!(
            decide_callback(
                "POST /auth/callback HTTP/1.1\r\nHost: 127.0.0.1:5000",
                5000,
                "ST",
                None
            ),
            CallbackDecision::NotFound
        );
        // Saved client id is used when the callback does not carry one.
        assert!(matches!(
            decide_callback(&head("/auth/callback?code=C&state=ST", "127.0.0.1:5000"), 5000, "ST", Some("saved_1")),
            CallbackDecision::Finished(Ok(r)) if r.client_id == "saved_1"
        ));
        // First registration without an issued client id, or the placeholder, fails.
        for t in [
            "/auth/callback?code=C&state=ST",
            "/auth/callback?code=C&state=ST&client_id=dynamic_agent_client",
        ] {
            assert!(matches!(
                decide_callback(&head(t, "127.0.0.1:5000"), 5000, "ST", None),
                CallbackDecision::Finished(Err(_))
            ));
        }
        // A different client id than the saved one is refused.
        assert!(matches!(
            decide_callback(
                &head(
                    "/auth/callback?code=C&state=ST&client_id=other",
                    "127.0.0.1:5000"
                ),
                5000,
                "ST",
                Some("saved_1")
            ),
            CallbackDecision::Finished(Err(_))
        ));
        let denied = decide_callback(
            &head(
                "/auth/callback?state=ST&error=access_denied",
                "127.0.0.1:5000",
            ),
            5000,
            "ST",
            None,
        );
        assert!(
            matches!(denied, CallbackDecision::Finished(Err(m)) if m.contains("access_denied"))
        );
    }

    #[test]
    fn callback_response_has_security_headers() {
        let r = http_response(200, "OK", &page("t", "x", true));
        assert!(r.contains("Cache-Control: no-store"));
        assert!(r.contains("Referrer-Policy: no-referrer"));
        assert!(r.contains("default-src 'none'"));
        assert!(r.contains("script-src 'sha256-"));
    }

    #[tokio::test]
    async fn loopback_listener_accepts_one_valid_callback() {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)).await else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let cancel = CancellationToken::new();
        let waiter = tokio::spawn(async move {
            wait_for_callback(&listener, "STATE", None, Duration::from_secs(10), &cancel).await
        });
        let port = addr.port();
        let call = |target: String| async move {
            let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)).await else {
                return String::new();
            };
            let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
            let _ = s.write_all(req.as_bytes()).await;
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            String::from_utf8_lossy(&out).into_owned()
        };
        let bad = call("/auth/callback?code=X&state=WRONG".into()).await;
        assert!(bad.starts_with("HTTP/1.1 400"));
        let good = call("/auth/callback?code=THE_CODE&state=STATE&client_id=cid_9".into()).await;
        assert!(good.starts_with("HTTP/1.1 200") && good.contains("no-store"));
        let Ok(Ok(result)) = waiter.await else {
            panic!("callback")
        };
        assert_eq!(
            result,
            CallbackResult {
                code: "THE_CODE".into(),
                client_id: "cid_9".into()
            }
        );
    }

    #[tokio::test]
    async fn listener_times_out_and_cancels() {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)).await else {
            return;
        };
        let cancel = CancellationToken::new();
        let r = wait_for_callback(&listener, "S", None, Duration::from_millis(50), &cancel).await;
        assert!(matches!(r, Err(ProviderError::AuthFailed(_))));
        cancel.cancel();
        let r = wait_for_callback(&listener, "S", None, Duration::from_secs(5), &cancel).await;
        assert_eq!(r, Err(ProviderError::Cancelled));
    }

    #[test]
    fn responses_body_is_stateless_and_private() {
        let b = build_responses_body(&req());
        assert_eq!(b["store"], false);
        assert_eq!(b["stream"], true);
        assert_eq!(b["model"], "gpt-5.6");
        assert_eq!(b["max_output_tokens"], 500);
        assert_eq!(b["instructions"], "Eres ORION.\n\nCTX");
        assert_eq!(b["input"][0]["role"], "developer");
        assert_eq!(b["input"][1]["role"], "user");
        assert!(b.get("metadata").is_none() && b.get("user").is_none());
        let mut r = req();
        r.max_output_tokens = None;
        assert!(build_responses_body(&r).get("max_output_tokens").is_none());
    }

    #[test]
    fn response_events() {
        assert!(matches!(
            feed_response_event(&json!({"type":"response.output_text.delta","delta":"Hi"})),
            RStep::Delta(d) if d == "Hi"
        ));
        let RStep::Completed(Some(u)) = feed_response_event(&json!({"type":"response.completed",
            "response":{"usage":{"input_tokens":9,"output_tokens":2}}}))
        else {
            panic!("completed")
        };
        assert_eq!(
            (u.input_tokens, u.output_tokens, u.source),
            (Some(9), Some(2), UsageSource::Official)
        );
        assert!(matches!(
            feed_response_event(&json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}})),
            RStep::Failed(ProviderError::Incomplete(m)) if m.contains("max_output_tokens")
        ));
        assert!(matches!(
            feed_response_event(
                &json!({"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded","message":"slow"}}})
            ),
            RStep::Failed(ProviderError::QuotaExhausted(_))
        ));
        assert!(matches!(
            feed_response_event(&json!({"type":"error","code":"invalid_token","message":"x"})),
            RStep::Failed(ProviderError::AuthExpired)
        ));
        assert!(matches!(
            feed_response_event(&json!({"type":"response.created"})),
            RStep::Continue
        ));
    }

    #[test]
    fn http_errors() {
        assert_eq!(map_http_error(401, ""), ProviderError::AuthExpired);
        assert!(
            matches!(map_http_error(429, r#"{"error":{"message":"limit, token=abc123def456"}}"#), ProviderError::QuotaExhausted(m) if !m.contains("abc123def456"))
        );
        assert!(
            matches!(map_http_error(429, ""), ProviderError::QuotaExhausted(m) if !m.is_empty())
        );
        assert!(matches!(
            map_http_error(302, ""),
            ProviderError::Protocol(_)
        ));
        assert!(matches!(
            map_http_error(500, "boom"),
            ProviderError::Http { status: 500, .. }
        ));
    }

    #[test]
    fn quota_headers() {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(
            "x-ratelimit-limit-tokens",
            "1000".parse().unwrap_or_else(|_| panic!("h")),
        );
        h.insert(
            "x-ratelimit-remaining-tokens",
            "250".parse().unwrap_or_else(|_| panic!("h")),
        );
        let Some(q) = quota_from_headers(&h) else {
            panic!("quota")
        };
        assert_eq!(q.source, UsageSource::Official);
        assert_eq!(q.used_percent, Some(75.0));
        assert!(quota_from_headers(&reqwest::header::HeaderMap::new()).is_none());
    }

    #[tokio::test]
    async fn status_models_and_no_plain_secrets() {
        let store = Arc::new(MemoryStore::new());
        let a = GptAdapter::new(store.clone());
        assert_eq!(a.status().await.auth, AuthState::NotConnected);
        assert_eq!(a.models().await.err(), Some(ProviderError::NotConnected));
        assert_eq!(a.quota().await.source, UsageSource::Unknown);

        let s = Session {
            access_token: "AT".into(),
            refresh_token: Some("RT".into()),
            expires_at: now_secs() + 3_600,
            scope: SCOPES.into(),
            email: Some("a@b.c".into()),
        };
        assert!(a.inner.save_session(&s).is_ok());
        assert!(matches!(
            a.status().await.auth,
            AuthState::Connected {
                account: Some(_),
                ..
            }
        ));
        let m = a.models().await.unwrap_or_default();
        assert!(!m.is_empty() && m.iter().all(|x| x.cost == CostClass::PlanIncluded));
        assert!(m[0].cost_evidence.contains("chatgpt.tokens.use.direct"));
        // The valid token is returned without any network call.
        assert_eq!(
            a.inner.access_token(false).await.ok().as_deref(),
            Some("AT")
        );

        let no_plan = Session {
            scope: "openid offline_access".into(),
            ..s
        };
        assert!(a.inner.save_session(&no_plan).is_ok());
        assert!(
            matches!(a.status().await.auth, AuthState::Blocked { reason } if reason.contains("chatgpt.tokens.use.direct"))
        );
        assert!(matches!(a.models().await, Err(ProviderError::Blocked(_))));
        assert!(matches!(
            a.inner.access_token(false).await,
            Err(ProviderError::Blocked(_))
        ));
    }

    #[tokio::test]
    async fn send_without_login_is_not_connected() {
        let a = GptAdapter::new(Arc::new(MemoryStore::new()));
        let (tx, _rx) = mpsc::channel(4);
        let r = a.send(req(), tx, CancellationToken::new()).await;
        assert_eq!(r.err(), Some(ProviderError::NotConnected));
    }
}
