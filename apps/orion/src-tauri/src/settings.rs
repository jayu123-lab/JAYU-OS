//! ORION's own data folder and its non-secret settings file.
//! Nothing here reads or writes JAYU OS data (`%APPDATA%\JAYU OS`).

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use orion_hub_core::cost::UserAuthorizations;
use serde::{Deserialize, Serialize};

const SETTINGS_FILE: &str = "settings.json";

/// Only non-secret data lives here. Secrets go through the DPAPI store.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub authorizations: UserAuthorizations,
    /// The user says their Gemini plan is free (default: no).
    #[serde(default)]
    pub gemini_plan_declared_free: bool,
    /// The user says their ChatGPT account has no purchased credits, so the
    /// plan may be used (default: no). ORION cannot verify it.
    #[serde(default)]
    pub gpt_plan_only_confirmed: bool,
}

/// `JAYU_ORION_DATA_DIR` (tests) or `%LOCALAPPDATA%\JAYU-ORION`.
pub fn data_dir() -> Result<PathBuf, String> {
    if let Some(custom) = env::var_os("JAYU_ORION_DATA_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(custom));
    }
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|base| PathBuf::from(base).join("JAYU-ORION"))
        .ok_or_else(|| "no se encontró la carpeta LOCALAPPDATA".to_owned())
}

/// Creates the folders ORION needs. Never touches existing contents.
pub fn ensure_dirs(dir: &Path) -> io::Result<()> {
    for sub in ["memory", "secrets", "sandbox"] {
        fs::create_dir_all(dir.join(sub))?;
    }
    Ok(())
}

/// A missing or unreadable file gives the defaults (and is left untouched
/// until the user changes something).
#[must_use]
pub fn load(dir: &Path) -> Settings {
    fs::read_to_string(dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let target = dir.join(SETTINGS_FILE);
    let tmp = dir.join(format!("{SETTINGS_FILE}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orion_hub_core::provider::ProviderId;

    #[test]
    fn round_trip_keeps_authorizations() {
        let dir = std::env::temp_dir().join(format!("orion-settings-{}", std::process::id()));
        let mut settings = Settings::default();
        settings.authorizations.allow(ProviderId::OpenCode, "m-1");
        save(&dir, &settings).unwrap();
        let back = load(&dir);
        assert!(back.authorizations.is_allowed(ProviderId::OpenCode, "m-1"));
        assert!(!back.gemini_plan_declared_free);
        assert!(!back.gpt_plan_only_confirmed);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod declaration_tests {
    use super::*;

    #[test]
    fn old_settings_files_default_to_not_declared() {
        let s: Settings = serde_json::from_str(r#"{"gemini_plan_declared_free":true}"#).unwrap();
        assert!(s.gemini_plan_declared_free);
        assert!(!s.gpt_plan_only_confirmed);
        assert!(!Settings::default().gpt_plan_only_confirmed);
    }
}
