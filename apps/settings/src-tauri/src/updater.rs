//! Updates from JAYU OS's own repository. Nothing is installed unless its
//! manifest carries a valid Ed25519 signature from the release key pinned
//! below, and the installer matches the size and SHA-256 the manifest gives.
//! Every failure is an `Err`: "up to date" is only ever reported after the
//! repository answered and the signature checked out.

use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use norbanner_update::{
    Asset, Manifest, Trust, Version, installer_of, offered_version, parse_public_key, verify_asset,
};

/// The repository the updates come from, and nothing else.
pub const REPOSITORY: &str = "jayu123-lab/JAYU-OS";

/// The release public key, 64 hex digits. Empty until the key has been
/// generated on the user's machine (docs/UPDATES.md): until then no request
/// leaves the machine and every check fails with a clear error.
const RELEASE_PUBLIC_KEY: &str = "";

const API: &str = "https://api.github.com";
const USER_AGENT: &str = "JAYU-OS-updater";
const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_JSON: u64 = 1024 * 1024;
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// A verified, newer release. Only built by `find_update`.
#[derive(Clone)]
pub struct Release {
    pub manifest: Manifest,
    installer: Asset,
    installer_api_url: String,
}

#[derive(serde::Deserialize)]
struct ApiRelease {
    tag_name: String,
    assets: Vec<ApiAsset>,
}

#[derive(serde::Deserialize)]
struct ApiAsset {
    name: String,
    url: String,
}

/// Asks the repository for the latest stable release and verifies it.
/// `Ok(None)` means the installed version is the newest one, verified.
///
/// # Errors
/// Fails, never reporting "up to date", when no key is pinned, the
/// repository cannot be reached, or the release is not signed by that key.
pub fn find_update(installed: &str) -> Result<Option<Release>, String> {
    // Refused before any request: with no key pinned, nothing leaves the machine.
    let trust = trust()?;
    let installed = Version::parse(installed).map_err(|error| error.to_string())?;
    let latest: ApiRelease = fetch_json(&format!("{API}/repos/{REPOSITORY}/releases/latest"))?;
    let manifest_bytes = download(
        &asset_url(&latest, "manifest.json")?,
        "application/octet-stream",
        MAX_MANIFEST,
        |_, _| {},
    )?;
    let signature = download(
        &asset_url(&latest, "manifest.json.sig")?,
        "application/octet-stream",
        64,
        |_, _| {},
    )?;
    let signature: [u8; 64] = signature
        .as_slice()
        .try_into()
        .map_err(|_| "the release signature is not 64 bytes".to_string())?;
    let manifest = trust
        .verify_manifest(&manifest_bytes, &signature)
        .map_err(|error| error.to_string())?;
    if offered_version(installed, &manifest, &latest.tag_name)
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Ok(None);
    }
    let installer = installer_of(&manifest)
        .map_err(|error| error.to_string())?
        .clone();
    let installer_api_url = asset_url(&latest, &installer.name)?;
    Ok(Some(Release {
        manifest,
        installer,
        installer_api_url,
    }))
}

/// Downloads the installer of a verified release into a fresh folder, and
/// checks it against the manifest before anything can run it.
///
/// # Errors
/// Fails on a network error, a size over the limit, or a wrong size or hash.
pub fn download_installer(
    release: &Release,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    if release.installer.size > MAX_INSTALLER {
        return Err("the installer is larger than an update may be".into());
    }
    let bytes = download(
        &release.installer_api_url,
        "application/octet-stream",
        release.installer.size,
        progress,
    )?;
    verify_asset(&release.installer, &bytes).map_err(|error| error.to_string())?;
    let folder = env::temp_dir()
        .join("JAYU-OS-update")
        .join(&release.manifest.version);
    // A leftover from an earlier try is replaced, never trusted.
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let path = folder.join(&release.installer.name);
    fs::write(&path, &bytes).map_err(|error| error.to_string())?;
    Ok(path)
}

/// Downloads, verifies and installs a release, keeping the user's data.
/// `installing` runs just before the installer starts.
///
/// # Errors
/// Fails when the download or verification fails, or the installer stops
/// with an error; the data is restored from the backup in that case.
pub fn download_and_install(
    release: &Release,
    progress: impl FnMut(u64, Option<u64>),
    installing: impl FnOnce(),
) -> Result<(), String> {
    let path = download_installer(release, progress)?;
    installing();
    install(release, &path)
}

/// Runs the signed installer silently as an update, after backing up the
/// user's data folder. The installer's own update mode keeps what the user
/// has; the backup covers a failed or interrupted run.
fn install(release: &Release, installer: &Path) -> Result<(), String> {
    // The file is read once more: it must still be the verified installer.
    let bytes = fs::read(installer).map_err(|error| error.to_string())?;
    verify_asset(&release.installer, &bytes).map_err(|error| error.to_string())?;
    let data = norbanner_config::data_dir();
    let state_folder = state_folder();
    let backup = state_folder.join("backup");
    let _ = fs::remove_dir_all(&state_folder);
    fs::create_dir_all(&state_folder).map_err(|error| error.to_string())?;
    if data.exists() {
        copy_tree(&data, &backup)
            .map_err(|error| format!("could not back up your data: {error}"))?;
    }
    write_state(&release.manifest.version)?;
    let status = Command::new(installer)
        .args(["/UPDATE", "/S"])
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        restore(&backup, &data);
        let _ = fs::remove_dir_all(&state_folder);
        return Err(format!("the installer stopped with {status}"));
    }
    let _ = fs::remove_dir_all(&state_folder);
    Ok(())
}

/// Called at startup. An update that was interrupted (the process was killed
/// mid-install) is undone: the data is put back from the backup. Otherwise the
/// leftover backup of a finished update is removed.
pub fn recover() {
    let state_folder = state_folder();
    let Some(state) = fs::read_to_string(state_folder.join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    else {
        return;
    };
    let current = env!("CARGO_PKG_VERSION");
    let target = state.get("to").and_then(serde_json::Value::as_str);
    let origin = state.get("from").and_then(serde_json::Value::as_str);
    if origin == Some(current) && target != Some(current) {
        restore(&state_folder.join("backup"), &norbanner_config::data_dir());
    }
    let _ = fs::remove_dir_all(&state_folder);
}

fn trust() -> Result<Trust, String> {
    if RELEASE_PUBLIC_KEY.is_empty() {
        return Err("no release key is set in this build, so updates are off".into());
    }
    let key = parse_public_key(RELEASE_PUBLIC_KEY).map_err(|error| error.to_string())?;
    Ok(Trust::pinned(key))
}

fn asset_url(release: &ApiRelease, name: &str) -> Result<String, String> {
    release
        .assets
        .iter()
        .find(|asset: &&ApiAsset| asset.name == name)
        .map(|asset| asset.url.clone())
        .ok_or_else(|| format!("the release has no {name}"))
}

fn fetch_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let bytes = download(url, "application/vnd.github+json", MAX_JSON, |_, _| {})?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("GitHub sent an unexpected answer: {error}"))
}

/// Reads one GitHub URL. The token is sent to GitHub only; a redirect to
/// the file's storage is followed without it.
fn download(
    url: &str,
    accept: &str,
    limit: u64,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .user_agent(USER_AGENT)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build(),
    );
    let mut target = url.to_string();
    let mut authorised = target.starts_with(API);
    for _ in 0..=MAX_REDIRECTS {
        if !target.starts_with("https://") {
            return Err("the update would come from a non-secure address".into());
        }
        let mut request = agent.get(&target).header("Accept", accept);
        if authorised && let Some(token) = token() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(|error| network_error(&error))?;
        if response.status().is_redirection() {
            target = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or("GitHub redirected to nothing")?
                .to_string();
            authorised = false;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!("GitHub answered {}", response.status()));
        }
        return read_limited(response.body_mut(), limit, &mut progress);
    }
    Err("GitHub redirected too many times".into())
}

fn read_limited(
    body: &mut ureq::Body,
    limit: u64,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    let mut reader = body.with_config().limit(limit.saturating_add(1)).reader();
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut chunk)
            .map_err(|error: io::Error| error.to_string())?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() as u64 > limit {
            return Err("the download is larger than the release says".into());
        }
        progress(bytes.len() as u64, Some(limit));
    }
    Ok(bytes)
}

fn network_error(error: &ureq::Error) -> String {
    format!("the repository could not be reached ({error})")
}

/// The token that lets the app read the private repository. The user stores
/// a read-only token once with scripts/store-update-token.ps1; it is kept
/// encrypted for this Windows account, and the assistant never asks for it.
fn token() -> Option<String> {
    let bytes = fs::read(norbanner_config::data_dir().join("update-token.bin")).ok()?;
    let plain = unprotect(&bytes)?;
    String::from_utf8(plain)
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

#[cfg(windows)]
fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData};

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).ok()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` borrows `bytes` for the duration of the call; with no
    // UI flags, Windows decrypts only for this user account.
    let status = unsafe { CryptUnprotectData(&input, None, None, None, None, 0x1, &mut output) };
    status.ok()?;
    // SAFETY: on success the output is a buffer Windows allocated with
    // LocalAlloc; it is copied out and then freed exactly once.
    let plain =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    // SAFETY: the same buffer, freed once.
    let _ = unsafe { LocalFree(Some(HLOCAL(output.pbData.cast()))) };
    Some(plain)
}

#[cfg(not(windows))]
fn unprotect(_bytes: &[u8]) -> Option<Vec<u8>> {
    None
}

/// Holds the backup and the state of an update in progress. It sits beside
/// the data folder, never inside it, so restoring the data cannot erase it.
fn state_folder() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("JAYU OS-update")
}

fn write_state(to: &str) -> Result<(), String> {
    let state = serde_json::json!({ "from": env!("CARGO_PKG_VERSION"), "to": to });
    fs::write(state_folder().join("state.json"), state.to_string())
        .map_err(|error| error.to_string())
}

fn restore(backup: &Path, data: &Path) {
    if backup.exists()
        && let Err(error) = copy_tree(backup, data)
    {
        eprintln!("norbanner-settings: could not restore the data: {error}");
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
