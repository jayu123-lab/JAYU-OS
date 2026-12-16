//! The commands the UI calls (names and shapes are what `ui/js/api.js`
//! expects). Every command is async, returns `{kind, detail}` on failure and
//! never puts a token or key in a payload.

use std::{sync::Arc, time::Duration};

use norbanner_orion::{ConversationInfo, Provider};
use orion_hub_core::{
    orchestrator::{ChatInput, CouncilInput, CrossReviewInput, Seat},
    personality::Personality,
    provider::{ProviderAdapter, ProviderId},
    redact::redact,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};

use crate::{
    error::UiError,
    events::{self, Emit, Plan},
    state::{AdapterLease, AppState},
};

type St<'a> = State<'a, Arc<AppState>>;
type Res<T> = Result<T, UiError>;

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const MODELS_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_MESSAGE_CHARS: usize = 100_000;
const MAX_PERSONALITY_CHARS: usize = 20_000;

// ------------------------------------------------------------------ helpers

fn provider_of(text: &str) -> Res<ProviderId> {
    Provider::parse(text)
        .ok_or_else(|| UiError::invalid(&format!("proveedor no permitido: {text}")))
}

/// Takes the shared hold on the adapters, then picks one. Keep the lease alive
/// until the adapter call returns: it keeps the adapter from being replaced.
async fn leased(
    state: &AppState,
    provider: ProviderId,
) -> Res<(AdapterLease, Arc<dyn ProviderAdapter>)> {
    let lease = state.lease().await?;
    let adapter = lease
        .adapter(provider)
        .ok_or_else(|| UiError::invalid("proveedor no disponible"))?;
    Ok((lease, adapter))
}

/// The UI sends ids as numbers, but a `<select>` hands back text: accept both.
fn id_of(value: &Value, what: &str) -> Res<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| UiError::invalid(&format!("{what} no válido")))
}

fn redact_strings(value: &mut Value) {
    match value {
        Value::String(s) => *s = redact(s),
        Value::Array(items) => items.iter_mut().for_each(redact_strings),
        Value::Object(map) => map.values_mut().for_each(redact_strings),
        _ => {}
    }
}

fn conversation_json(c: &ConversationInfo) -> Value {
    json!({"id": c.id, "project": c.project, "title": c.title, "shared": c.shared, "created": c.created})
}

fn find_conversation(state: &AppState, id: i64) -> Res<ConversationInfo> {
    state
        .with_memory(|m| {
            for project in m.projects()? {
                if let Some(c) = m
                    .conversations(project.id)?
                    .into_iter()
                    .find(|c| c.id == id)
                {
                    return Ok(Some(c));
                }
            }
            Ok(None)
        })?
        .ok_or_else(|| UiError::invalid("conversación no encontrada"))
}

// ------------------------------------------------------------------- hub_*

const UNPROBED: &str = "Sin comprobar. Pulsa «Comprobar» para consultar.";

/// Status of one adapter. With `probe` false nothing is launched and no
/// network is used: the answer is "unknown", except for GPT, whose status only
/// reads the saved session.
async fn status_item(adapter: Arc<dyn ProviderAdapter>, probe: bool) -> Value {
    let id = adapter.id();
    let cheap = id == ProviderId::OpenAiGpt;
    let mut item = if probe || cheap {
        let (status, quota) = tokio::join!(
            tokio::time::timeout(STATUS_TIMEOUT, adapter.status()),
            tokio::time::timeout(STATUS_TIMEOUT, adapter.quota()),
        );
        let (auth, detail) = match status {
            Ok(s) => (
                serde_json::to_value(&s.auth).unwrap_or(Value::Null),
                s.detail.map_or(Value::Null, Value::String),
            ),
            Err(_) => (
                json!({"state": "unknown", "reason": "el proveedor no respondió en 10 s"}),
                Value::Null,
            ),
        };
        let quota = quota.unwrap_or_else(|_| orion_hub_core::provider::QuotaInfo::unknown());
        json!({
            "provider": id.as_str(),
            "auth": auth,
            "detail": detail,
            "quota": serde_json::to_value(&quota).unwrap_or(Value::Null),
        })
    } else {
        let mut quota = orion_hub_core::provider::QuotaInfo::unknown();
        quota.summary = "Sin comprobar".into();
        json!({
            "provider": id.as_str(),
            "auth": {"state": "unknown", "reason": UNPROBED},
            "detail": Value::Null,
            "quota": serde_json::to_value(&quota).unwrap_or(Value::Null),
        })
    };
    if let Some(map) = item.as_object_mut() {
        map.insert("probed".into(), json!(probe));
    }
    redact_strings(&mut item);
    item
}

/// `probe` false (default): no process is launched. `probe` true: asks the
/// providers (all, or just `provider`).
#[tauri::command]
pub async fn hub_status(
    state: St<'_>,
    probe: Option<bool>,
    provider: Option<String>,
) -> Res<Value> {
    let probe = probe.unwrap_or(false);
    let only = provider.as_deref().map(provider_of).transpose()?;
    let lease = state.lease().await?;
    let queries = lease
        .all()
        .into_iter()
        .filter(|a| only.is_none_or(|id| a.id() == id))
        .map(|adapter| status_item(adapter, probe));
    Ok(Value::Array(futures_util::future::join_all(queries).await))
}

/// A fresh quota reading for one provider (the UI's refresh button).
#[tauri::command]
pub async fn hub_refresh_quota(state: St<'_>, provider: String) -> Res<Value> {
    let id = provider_of(&provider)?;
    let (_lease, adapter) = leased(&state, id).await?;
    let quota = tokio::time::timeout(STATUS_TIMEOUT, adapter.quota())
        .await
        .map_err(|_| UiError::new("timeout", "el proveedor no respondió"))?;
    let mut value = serde_json::to_value(&quota).map_err(|e| UiError::internal(&e.to_string()))?;
    redact_strings(&mut value);
    Ok(value)
}

#[tauri::command]
pub fn get_declarations(state: St<'_>) -> Res<Value> {
    serde_json::to_value(state.declarations()?).map_err(|e| UiError::internal(&e.to_string()))
}

/// Only `gpt_plan_only_confirmed` and `gemini_plan_declared_free`. Both are
/// the user's word; ORION cannot verify them.
#[tauri::command]
pub async fn set_declaration(state: St<'_>, name: String, value: bool) -> Res<Value> {
    let declarations = state.set_declaration(&name, value).await?;
    serde_json::to_value(declarations).map_err(|e| UiError::internal(&e.to_string()))
}

#[tauri::command]
pub async fn hub_connect(state: St<'_>, provider: String) -> Res<Value> {
    let (_lease, adapter) = leased(&state, provider_of(&provider)?).await?;
    let flow = adapter.connect().await.map_err(|e| UiError::from(&e))?;
    let mut value = serde_json::to_value(flow).map_err(|e| UiError::internal(&e.to_string()))?;
    redact_strings(&mut value);
    Ok(value)
}

#[tauri::command]
pub async fn hub_disconnect(state: St<'_>, provider: String) -> Res<()> {
    let (_lease, adapter) = leased(&state, provider_of(&provider)?).await?;
    adapter.disconnect().await.map_err(|e| UiError::from(&e))
}

#[tauri::command]
pub async fn hub_models(state: St<'_>, provider: String) -> Res<Value> {
    let id = provider_of(&provider)?;
    let (_lease, adapter) = leased(&state, id).await?;
    let models = tokio::time::timeout(MODELS_TIMEOUT, adapter.models())
        .await
        .map_err(|_| UiError::new("timeout", "el proveedor no respondió"))?
        .map_err(|e| UiError::from(&e))?;
    let allowed = state
        .settings
        .lock()
        .map_err(|_| UiError::internal("ajustes bloqueados"))?
        .authorizations
        .clone();
    let items = models
        .iter()
        .map(|m| {
            let mut item = serde_json::to_value(m).unwrap_or(Value::Null);
            if let Some(map) = item.as_object_mut() {
                map.insert("authorized".into(), json!(allowed.is_allowed(id, &m.id)));
            }
            redact_strings(&mut item);
            item
        })
        .collect();
    Ok(Value::Array(items))
}

#[tauri::command]
pub async fn hub_authorize_model(
    state: St<'_>,
    provider: String,
    model: String,
    allowed: bool,
) -> Res<()> {
    let id = provider_of(&provider)?;
    if model.is_empty() || model.len() > 200 {
        return Err(UiError::invalid("modelo no válido"));
    }
    state.save_settings(|s| {
        if allowed {
            s.authorizations.allow(id, &model);
        } else {
            s.authorizations.revoke(id, &model);
        }
    })
}

#[tauri::command]
pub fn get_limits(state: St<'_>) -> Res<Value> {
    serde_json::to_value(state.orchestrator()?.limits())
        .map_err(|e| UiError::internal(&e.to_string()))
}

// ------------------------------------------------------ projects and consent

#[tauri::command]
pub async fn list_projects(state: St<'_>) -> Res<Value> {
    let projects = state.with_memory(|m| m.projects())?;
    Ok(Value::Array(
        projects
            .iter()
            .map(|p| json!({"id": p.id, "name": p.name}))
            .collect(),
    ))
}

#[tauri::command]
pub async fn create_project(state: St<'_>, name: String) -> Res<Value> {
    let name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(UiError::invalid(
            "el nombre debe tener entre 1 y 80 caracteres",
        ));
    }
    let id = state.with_memory(|m| m.project(&name))?;
    Ok(json!({"id": id, "name": name}))
}

#[tauri::command]
pub async fn list_conversations(state: St<'_>, project: Value) -> Res<Value> {
    let project = id_of(&project, "proyecto")?;
    let items = state.with_memory(|m| m.conversations(project))?;
    Ok(Value::Array(items.iter().map(conversation_json).collect()))
}

#[tauri::command]
pub async fn create_conversation(state: St<'_>, project: Value, title: String) -> Res<Value> {
    let project = id_of(&project, "proyecto")?;
    let title = title.trim();
    let title = if title.is_empty() {
        "Nueva conversación"
    } else {
        title
    };
    if title.chars().count() > 120 {
        return Err(UiError::invalid("el título es demasiado largo"));
    }
    let known = state.with_memory(|m| Ok(m.projects()?.iter().any(|p| p.id == project)))?;
    if !known {
        return Err(UiError::invalid("proyecto no encontrado"));
    }
    let id = state.with_memory(|m| m.conversation(Some(project), title))?;
    Ok(conversation_json(&find_conversation(&state, id)?))
}

#[tauri::command]
pub async fn get_messages(state: St<'_>, conversation: Value) -> Res<Value> {
    let conversation = id_of(&conversation, "conversación")?;
    let messages = state.with_memory(|m| m.messages(conversation))?;
    Ok(Value::Array(
        messages
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "role": m.role,
                    "origin": m.origin.as_str(),
                    "provider": m.provider.map(Provider::as_str),
                    "model": m.model,
                    "content": m.content,
                    "flagged": m.flagged,
                })
            })
            .collect(),
    ))
}

#[tauri::command]
pub async fn get_consent(state: St<'_>, conversation: Value) -> Res<Value> {
    let conversation = id_of(&conversation, "conversación")?;
    let info = find_conversation(&state, conversation)?;
    let providers = state.with_memory(|m| {
        let mut map = serde_json::Map::new();
        for p in Provider::ALL {
            map.insert(
                p.as_str().to_owned(),
                json!(m.provider_consent(conversation, p)?),
            );
        }
        Ok(map)
    })?;
    Ok(json!({"shared": info.shared, "providers": providers}))
}

#[tauri::command]
pub async fn set_sharing(state: St<'_>, conversation: Value, shared: bool) -> Res<()> {
    let conversation = id_of(&conversation, "conversación")?;
    find_conversation(&state, conversation)?;
    state.with_memory(|m| m.allow_sharing(conversation, shared))
}

#[tauri::command]
pub async fn set_consent(
    state: St<'_>,
    conversation: Value,
    provider: String,
    allowed: bool,
) -> Res<()> {
    let conversation = id_of(&conversation, "conversación")?;
    let provider = provider_of(&provider)?;
    find_conversation(&state, conversation)?;
    state.with_memory(|m| m.set_provider_consent(conversation, provider, allowed))
}

// ---------------------------------------------------------------- sending

#[derive(Deserialize)]
pub struct SeatArg {
    provider: String,
    model: String,
}

impl SeatArg {
    fn seat(&self) -> Res<Seat> {
        if self.model.is_empty() || self.model.len() > 200 {
            return Err(UiError::invalid("modelo no válido"));
        }
        Ok(Seat {
            provider: provider_of(&self.provider)?,
            model: self.model.clone(),
        })
    }
}

#[derive(Deserialize)]
pub struct CouncilArg {
    members: Vec<SeatArg>,
    synthesizer: SeatArg,
    authorized: bool,
}

#[allow(clippy::too_many_arguments)]
fn build_plan(
    conversation: i64,
    text: String,
    mode: &str,
    provider: Option<&str>,
    model: Option<String>,
    reviewer: Option<&SeatArg>,
    message_id: Option<i64>,
    council: Option<&CouncilArg>,
) -> Res<Plan> {
    match mode {
        "individual" => {
            let provider =
                provider_of(provider.ok_or_else(|| UiError::invalid("falta el proveedor"))?)?;
            let model = model
                .filter(|m| !m.is_empty())
                .ok_or_else(|| UiError::invalid("falta el modelo"))?;
            Ok(Plan::Chat(ChatInput {
                conversation,
                provider,
                model,
                message: text,
            }))
        }
        "cross_review" => Ok(Plan::Review(CrossReviewInput {
            conversation,
            reviewer: reviewer
                .ok_or_else(|| UiError::invalid("falta el revisor"))?
                .seat()?,
            message_id: message_id.ok_or_else(|| UiError::invalid("falta el mensaje a revisar"))?,
            question: Some(text),
            // Only a button press in the UI sends this mode.
            user_requested: true,
        })),
        "council" => {
            let council =
                council.ok_or_else(|| UiError::invalid("falta la configuración del Consejo"))?;
            if !council.authorized {
                return Err(UiError::invalid(
                    "el Consejo necesita tu autorización explícita",
                ));
            }
            Ok(Plan::Council(CouncilInput {
                conversation,
                message: text,
                members: council
                    .members
                    .iter()
                    .map(SeatArg::seat)
                    .collect::<Res<Vec<_>>>()?,
                synthesizer: council.synthesizer.seat()?,
                authorized: true,
            }))
        }
        other => Err(UiError::invalid(&format!("modo no válido: {other}"))),
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_message(
    app: AppHandle,
    state: St<'_>,
    conversation: Value,
    text: String,
    mode: String,
    provider: Option<String>,
    model: Option<String>,
    reviewer: Option<SeatArg>,
    message_id: Option<Value>,
    council: Option<CouncilArg>,
) -> Res<Value> {
    let conversation = id_of(&conversation, "conversación")?;
    if text.trim().is_empty() || text.chars().count() > MAX_MESSAGE_CHARS {
        return Err(UiError::invalid(
            "el mensaje está vacío o es demasiado largo",
        ));
    }
    let message_id = match message_id {
        Some(Value::Null) | None => None,
        Some(v) => Some(id_of(&v, "mensaje")?),
    };
    let plan = build_plan(
        conversation,
        text,
        &mode,
        provider.as_deref(),
        model,
        reviewer.as_ref(),
        message_id,
        council.as_ref(),
    )?;
    let state: Arc<AppState> = Arc::clone(&state);
    // Slot FIRST, then the orchestrator: a declaration or personality change
    // (which takes the slot) cannot slip in between and leave a stale one.
    let slot = state.begin_request().ok_or_else(UiError::busy)?;
    let orch = state.orchestrator()?;
    let request_id = slot.id.clone();
    let token = slot.token.clone();
    let emit: Emit = {
        let app = app.clone();
        Arc::new(move |payload| {
            let _ = app.emit("hub-event", payload);
        })
    };
    let failure_emit = Arc::clone(&emit);
    let failure_id = request_id.clone();
    tauri::async_runtime::spawn(async move {
        // The slot is freed when this task ends, even if it panics.
        let _slot = slot;
        let task = tokio::spawn(events::run(
            Arc::clone(&orch),
            plan,
            token,
            failure_id.clone(),
            message_id,
            Arc::clone(&emit),
        ));
        if task.await.is_err() {
            orch.set_event_sink(None);
            failure_emit(json!({
                "requestId": failure_id,
                "provider": "",
                "model": "",
                "kind": "error",
                "error": {"kind": "internal", "detail": "la petición falló internamente"},
            }));
        }
    });
    Ok(json!({"requestId": request_id}))
}

#[tauri::command]
pub fn cancel_request(state: St<'_>, request_id: String) -> Res<()> {
    state.cancel(&request_id);
    Ok(())
}

// ------------------------------------------------------------- personality

#[tauri::command]
pub async fn get_personality(state: St<'_>) -> Res<Value> {
    let current = Personality::load(&state.dir);
    let is_default = current.text() == Personality::default().text();
    Ok(json!({"text": current.text(), "isDefault": is_default}))
}

#[tauri::command]
pub async fn save_personality(state: St<'_>, text: String) -> Res<()> {
    if text.trim().is_empty() || text.chars().count() > MAX_PERSONALITY_CHARS {
        return Err(UiError::invalid(
            "la personalidad está vacía o es demasiado larga",
        ));
    }
    apply_personality(&state, Personality::from_text(text))
}

#[tauri::command]
pub async fn reset_personality(state: St<'_>) -> Res<()> {
    apply_personality(&state, Personality::default())
}

fn apply_personality(state: &AppState, personality: Personality) -> Res<()> {
    // Checked first so a refused change does not leave the file changed.
    if state.orchestrator().is_err() {
        return Err(UiError::internal("el orquestador no está disponible"));
    }
    personality.save(&state.dir).map_err(|e| {
        UiError::internal(&format!("no se pudo guardar la personalidad: {}", e.kind()))
    })?;
    state.replace_personality(personality)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orion_hub_core::mock::{MockProvider, Scenario};

    #[tokio::test]
    async fn status_without_probe_reports_unknown_and_does_not_ask_the_adapter() {
        let mock = MockProvider::new(ProviderId::OpenAiCodex, Scenario::ok("x"));
        let adapter: Arc<dyn ProviderAdapter> = mock;
        let item = status_item(adapter, false).await;
        assert_eq!(item["auth"]["state"], "unknown");
        assert_eq!(item["auth"]["reason"], UNPROBED);
        assert_eq!(item["probed"], false);
        assert_eq!(item["quota"]["source"], "unknown");
    }

    #[tokio::test]
    async fn status_with_probe_asks_the_adapter() {
        let mock = MockProvider::new(ProviderId::OpenAiCodex, Scenario::ok("x"));
        let adapter: Arc<dyn ProviderAdapter> = mock;
        let item = status_item(adapter, true).await;
        assert_eq!(item["probed"], true);
        assert_ne!(item["auth"]["reason"], UNPROBED);
    }
}
