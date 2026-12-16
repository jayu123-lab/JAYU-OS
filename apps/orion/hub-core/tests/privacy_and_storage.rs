//! Persistence, project isolation, consent and credential protection.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use norbanner_orion::{Memory, Origin};
use orion_hub_core::{
    consent::{self, NO_CONSENT_NOTICE},
    orchestrator::Limits,
    redact::redact,
    secrets::{MemoryStore, SecretStore},
    vault::VaultCipher,
};

#[test]
fn conversations_persist_after_reopening_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let store = MemoryStore::new();
    let (project, conversation) = {
        let memory =
            Memory::open_with_cipher(&path, Box::new(VaultCipher::from_store(&store).unwrap()))
                .unwrap();
        let project = memory.project("alfa").unwrap();
        let conversation = memory.conversation(Some(project), "charla").unwrap();
        memory
            .add_message(
                conversation,
                "user",
                Origin::User,
                None,
                None,
                "mensaje secreto-12345",
            )
            .unwrap();
        memory
            .add_message(
                conversation,
                "assistant",
                Origin::Assistant,
                Some(GPT),
                Some("mock-free"),
                "respuesta guardada",
            )
            .unwrap();
        (project, conversation)
    };
    let reopened =
        Memory::open_with_cipher(&path, Box::new(VaultCipher::from_store(&store).unwrap()))
            .unwrap();
    let messages = reopened.messages(conversation).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].content, "mensaje secreto-12345");
    assert_eq!(messages[1].provider, Some(GPT));
    assert_eq!(reopened.conversations(project).unwrap().len(), 1);

    // The text is not readable in the files on disk.
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("secreto-12345"));
    }
}

#[test]
fn a_different_key_cannot_read_the_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let conversation = {
        let memory =
            Memory::open_with_cipher(&path, Box::new(VaultCipher::from_key([1; 32]))).unwrap();
        let conversation = memory.conversation(None, "c").unwrap();
        memory
            .add_message(conversation, "user", Origin::User, None, None, "hola")
            .unwrap();
        conversation
    };
    let other = Memory::open_with_cipher(&path, Box::new(VaultCipher::from_key([2; 32]))).unwrap();
    assert!(other.messages(conversation).is_err());
}

#[test]
fn projects_are_isolated_from_each_other() {
    let memory = Memory::in_memory().unwrap();
    let a = memory.project("a").unwrap();
    let b = memory.project("b").unwrap();
    memory
        .record_decision(a, "base", "decision-solo-de-a")
        .unwrap();
    memory
        .record_decision(b, "base", "decision-solo-de-b")
        .unwrap();
    let conv_a = memory.conversation(Some(a), "ca").unwrap();
    let conv_b = memory.conversation(Some(b), "cb").unwrap();
    memory.allow_sharing(conv_b, true).unwrap();
    memory.set_provider_consent(conv_b, GPT, true).unwrap();
    assert_eq!(memory.conversations(a).unwrap().len(), 1);
    assert_eq!(memory.conversations(b).unwrap().len(), 1);
    let context = consent::build_context(&memory, conv_b, GPT, 4000).unwrap();
    assert!(context.shared);
    assert!(context.context.contains("decision-solo-de-b"));
    assert!(!context.context.contains("decision-solo-de-a"));
    // Conversation A was never shared: nothing of it is built.
    assert!(
        !consent::build_context(&memory, conv_a, GPT, 4000)
            .unwrap()
            .shared
    );
}

#[tokio::test]
async fn without_consent_the_provider_gets_no_history() {
    let mock = ok(GPT, "ok");
    let h = harness(std::slice::from_ref(&mock), &[], Limits::default());
    {
        let m = h.memory.lock().unwrap();
        m.add_message(
            h.conversation,
            "user",
            Origin::User,
            None,
            None,
            "historial-privado",
        )
        .unwrap();
    }
    let answer = chat(&h, GPT, "pregunta nueva").await.unwrap();
    let request = mock.last_request().unwrap();
    assert!(request.context.is_empty());
    assert!(
        !request
            .messages
            .iter()
            .any(|m| m.content.contains("historial-privado"))
    );
    assert_eq!(request.messages.len(), 1);
    assert_eq!(request.messages[0].content, "pregunta nueva");
    assert_eq!(answer.context_notice.as_deref(), Some(NO_CONSENT_NOTICE));
}

#[tokio::test]
async fn consent_is_per_provider() {
    let allowed = ok(GPT, "ok");
    let denied = ok(GEMINI, "ok");
    let h = harness(
        &[allowed.clone(), denied.clone()],
        &[GPT],
        Limits::default(),
    );
    {
        let m = h.memory.lock().unwrap();
        m.add_message(
            h.conversation,
            "user",
            Origin::User,
            None,
            None,
            "historial-privado",
        )
        .unwrap();
    }
    chat(&h, GPT, "una").await.unwrap();
    chat(&h, GEMINI, "dos").await.unwrap();
    assert!(
        allowed
            .last_request()
            .unwrap()
            .context
            .contains("historial-privado")
    );
    assert!(denied.last_request().unwrap().context.is_empty());
}

#[test]
fn secret_store_isolates_providers_and_orion() {
    let store = MemoryStore::new();
    store.set(GPT, "token", b"secreto-gpt").unwrap();
    assert_eq!(store.get(GPT, "token").unwrap(), b"secreto-gpt");
    assert!(store.get(GEMINI, "token").is_none());
    assert!(store.get_orion("token").is_none());
    assert!(store.set(GPT, "../x", b"a").is_err());
    store.delete(GPT, "token").unwrap();
    assert!(store.get(GPT, "token").is_none());
}

#[test]
fn vault_key_is_created_once_and_reused() {
    let store = MemoryStore::new();
    let first = VaultCipher::from_store(&store).unwrap();
    let second = VaultCipher::from_store(&store).unwrap();
    use norbanner_orion::Cipher;
    let sealed = first.seal(b"hola mundo").unwrap();
    assert!(!sealed.windows(4).any(|w| w == b"hola"));
    assert_eq!(second.open(&sealed).unwrap(), b"hola mundo");
    let mut tampered = sealed.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    assert!(second.open(&tampered).is_err());
}

#[cfg(windows)]
#[test]
fn dpapi_file_does_not_contain_the_secret_in_clear() {
    use orion_hub_core::secrets::DpapiStore;
    let dir = tempfile::tempdir().unwrap();
    let store = DpapiStore::new(dir.path());
    store.set(GPT, "refresh", b"super-secreto-9876").unwrap();
    let file = dir
        .path()
        .join("secrets")
        .join("openai-gpt")
        .join("refresh.bin");
    let bytes = std::fs::read(&file).unwrap();
    assert!(!bytes.windows(10).any(|w| w == b"super-secr"));
    assert_eq!(store.get(GPT, "refresh").unwrap(), b"super-secreto-9876");
    assert!(store.get(GEMINI, "refresh").is_none());
    // A file copied under another provider's folder cannot be opened there.
    let other = dir.path().join("secrets").join("google-gemini");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::copy(&file, other.join("refresh.bin")).unwrap();
    assert!(store.get(GEMINI, "refresh").is_none());
    store.delete(GPT, "refresh").unwrap();
    assert!(store.get(GPT, "refresh").is_none());
}

#[cfg(windows)]
#[test]
fn memory_key_lives_in_the_orion_scope_protected_by_dpapi() {
    use orion_hub_core::secrets::DpapiStore;
    let dir = tempfile::tempdir().unwrap();
    let store = DpapiStore::new(dir.path());
    let _ = VaultCipher::from_store(&store).unwrap();
    assert!(
        dir.path()
            .join("secrets")
            .join("orion")
            .join("memory-key.bin")
            .exists()
    );
}

#[test]
fn redaction_hides_tokens_in_errors_and_logs() {
    let text =
        "fallo: Bearer eyAbc123.def456 y sk-live-abcdefgh12345678 con ?refresh_token=zzz999&x=1";
    let out = redact(text);
    for secret in ["eyAbc123", "abcdefgh12345678", "zzz999"] {
        assert!(!out.contains(secret), "{out}");
    }
    assert!(out.contains("x=1"));
}
