//! JAYU Update: the checks that must pass before any update is installed.
//!
//! The flow is fixed and each step can refuse:
//!
//! 1. The server answers with the newest release. If it cannot be reached,
//!    [`check`] says so; it never reports "up to date" without an answer.
//! 2. The release manifest is signed with the project's Ed25519 key. The
//!    signature covers the exact bytes of the manifest, and the key is pinned
//!    in the program. Without a pinned key nothing is accepted.
//! 3. The manifest must describe a stable release; pre-releases are refused.
//! 4. Every downloaded file must match the size and SHA-256 in the manifest.
//!
//! Only when all four pass may an installer be started. The network, the
//! backup and the installation live elsewhere; this crate only decides.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("the version \"{0}\" is not a stable x.y.z version")]
    NotStable(String),
    #[error("no public key is pinned, so no update can be verified")]
    NoPinnedKey,
    #[error("the public key is malformed")]
    BadKey,
    #[error("the manifest signature does not match")]
    BadSignature,
    #[error("the manifest is not valid JSON for a release: {0}")]
    BadManifest(String),
    #[error("the manifest is for the channel \"{0}\", not stable")]
    WrongChannel(String),
    #[error("the file {0} has the wrong size")]
    WrongSize(String),
    #[error("the file {0} does not match its SHA-256")]
    WrongHash(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A stable release version, `major.minor.patch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Accepts `1.2.3` and `v1.2.3`. Anything with a pre-release or build
    /// suffix (`1.2.3-beta`, `1.2.3+exp`) is refused: stable only.
    pub fn parse(text: &str) -> Result<Self> {
        let trimmed = text.strip_prefix('v').unwrap_or(text);
        let parts: Vec<&str> = trimmed.split('.').collect();
        let numbers: Option<Vec<u64>> = parts
            .iter()
            .map(|part| {
                (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| part.parse::<u64>().ok())
                    .flatten()
            })
            .collect();
        match numbers.as_deref() {
            Some([major, minor, patch]) => Ok(Self {
                major: *major,
                minor: *minor,
                patch: *patch,
            }),
            _ => Err(Error::NotStable(text.to_string())),
        }
    }
}

/// What the server answered when asked for the newest release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The installed version is the newest one.
    UpToDate(Version),
    /// A newer stable release exists.
    Available(Version),
    /// The server could not be asked. This is not "up to date".
    Unreachable,
}

/// Compares the installed version with the server's answer. `server` is
/// `Err` when the server could not be queried, and `Ok(None)` when it answered
/// without a release.
#[must_use]
pub fn check(installed: Version, server: std::result::Result<Option<Version>, ()>) -> Check {
    match server {
        Err(()) => Check::Unreachable,
        Ok(Some(newest)) if newest > installed => Check::Available(newest),
        Ok(_) => Check::UpToDate(installed),
    }
}

/// One downloadable file of a release.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// The signed description of one release.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub channel: String,
    pub assets: Vec<Asset>,
}

/// The public key pinned into the program. `None` until the project's key
/// exists: then every update is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trust {
    key: Option<[u8; 32]>,
}

impl Trust {
    #[must_use]
    pub const fn pinned(key: [u8; 32]) -> Self {
        Self { key: Some(key) }
    }

    #[must_use]
    pub const fn unconfigured() -> Self {
        Self { key: None }
    }

    /// Verifies `signature` over the exact `manifest_bytes`, then reads the
    /// manifest and requires the stable channel and a stable version.
    pub fn verify_manifest(&self, manifest_bytes: &[u8], signature: &[u8; 64]) -> Result<Manifest> {
        let key = self.key.ok_or(Error::NoPinnedKey)?;
        let verifying = VerifyingKey::from_bytes(&key).map_err(|_| Error::BadKey)?;
        let signature = Signature::from_bytes(signature);
        verifying
            .verify_strict(manifest_bytes, &signature)
            .map_err(|_| Error::BadSignature)?;
        let manifest: Manifest = serde_json::from_slice(manifest_bytes)
            .map_err(|error| Error::BadManifest(error.to_string()))?;
        if manifest.channel != "stable" {
            return Err(Error::WrongChannel(manifest.channel));
        }
        Version::parse(&manifest.version)?;
        Ok(manifest)
    }
}

/// Parses a 32-byte Ed25519 public key written as 64 hexadecimal digits.
pub fn parse_public_key(hex: &str) -> Result<[u8; 32]> {
    let bytes = decode_hex(hex).ok_or(Error::BadKey)?;
    bytes.try_into().map_err(|_| Error::BadKey)
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(text.get(index..index + 2)?, 16).ok())
        .collect()
}

/// The SHA-256 of `bytes`, in lowercase hexadecimal.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The public key that belongs to a release seed: what the program pins.
#[must_use]
pub fn public_key_of(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

/// Signs the exact bytes of a manifest with the release seed. This runs only
/// on the machine that keeps the key: never in the repository or in CI.
#[must_use]
pub fn sign_manifest(seed: &[u8; 32], manifest_bytes: &[u8]) -> [u8; 64] {
    SigningKey::from_bytes(seed).sign(manifest_bytes).to_bytes()
}

/// Checks a downloaded file against its manifest entry. Both size and hash
/// must match; a file that fails is discarded, never run.
pub fn verify_asset(asset: &Asset, bytes: &[u8]) -> Result<()> {
    if u64::try_from(bytes.len()).ok() != Some(asset.size) {
        return Err(Error::WrongSize(asset.name.clone()));
    }
    if !sha256_hex(bytes).eq_ignore_ascii_case(&asset.sha256) {
        return Err(Error::WrongHash(asset.name.clone()));
    }
    Ok(())
}

/// The release version a tag names, such as `v0.1.88`.
///
/// # Errors
/// Fails when the tag is not a stable `x.y.z` version.
pub fn tag_version(tag: &str) -> Result<Version> {
    Version::parse(tag)
}

/// A plain file name: no folder parts, no drive letters, nothing hidden.
#[must_use]
pub fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The single installer a verified manifest offers. A second installer, or a
/// name that could point outside the download folder, is refused before any
/// download starts.
///
/// # Errors
/// Fails when the manifest offers zero or several installers, or an unsafe name.
pub fn installer_of(manifest: &Manifest) -> Result<&Asset> {
    let mut setups = manifest
        .assets
        .iter()
        .filter(|asset| asset.name.ends_with("-setup.exe"));
    let installer = setups
        .next()
        .ok_or_else(|| Error::BadManifest("it offers no installer".into()))?;
    if setups.next().is_some() {
        return Err(Error::BadManifest(
            "it offers more than one installer".into(),
        ));
    }
    if !is_safe_file_name(&installer.name) {
        return Err(Error::BadManifest(format!(
            "the installer name {} is not a plain file name",
            installer.name
        )));
    }
    Ok(installer)
}

/// The version a verified manifest offers, when it is newer than the one
/// installed. The manifest must be for the release tag it was found under.
///
/// # Errors
/// Fails when the manifest's version and the release tag disagree.
pub fn offered_version(
    installed: Version,
    manifest: &Manifest,
    tag: &str,
) -> Result<Option<Version>> {
    let offered = Version::parse(&manifest.version)?;
    if tag_version(tag)? != offered {
        return Err(Error::BadManifest(format!(
            "it is for {} but the release is {tag}",
            manifest.version
        )));
    }
    Ok(match check(installed, Ok(Some(offered))) {
        Check::Available(newer) => Some(newer),
        Check::UpToDate(_) | Check::Unreachable => None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// A test-only key. The real signing key is kept outside the repository.
    fn test_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn manifest_json(version: &str, channel: &str) -> String {
        format!(
            r#"{{"version":"{version}","channel":"{channel}","assets":[
              {{"name":"JAYU-OS-Setup.exe","url":"https://github.com/jayu123-lab/JAYU-OS/releases/download/v{version}/JAYU-OS-Setup.exe","size":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}}]}}"#
        )
    }

    fn signed(manifest: &str) -> ([u8; 32], [u8; 64]) {
        let key = test_key();
        let signature = key.sign(manifest.as_bytes()).to_bytes();
        (key.verifying_key().to_bytes(), signature)
    }

    #[test]
    fn a_manifest_verifies_only_with_the_key_that_signed_it() {
        let seed = [7u8; 32];
        let other = [9u8; 32];
        let bytes = br#"{"version":"1.2.3","channel":"stable","assets":[]}"#;
        let signature = sign_manifest(&seed, bytes);
        assert!(
            Trust::pinned(public_key_of(&seed))
                .verify_manifest(bytes, &signature)
                .is_ok()
        );
        assert_eq!(
            Trust::pinned(public_key_of(&other)).verify_manifest(bytes, &signature),
            Err(Error::BadSignature)
        );
        assert_eq!(
            Trust::unconfigured().verify_manifest(bytes, &signature),
            Err(Error::NoPinnedKey)
        );
    }

    #[test]
    fn parses_stable_versions_and_refuses_the_rest() {
        assert_eq!(
            Version::parse("1.2.3").unwrap(),
            Version {
                major: 1,
                minor: 2,
                patch: 3
            }
        );
        assert_eq!(Version::parse("v0.10.0").unwrap().minor, 10);
        for text in ["1.2", "1.2.3-beta", "1.2.3+build", "a.b.c", "", "1..2"] {
            assert!(Version::parse(text).is_err(), "{text} must be refused");
        }
    }

    #[test]
    fn versions_compare_numerically_not_as_text() {
        let nine = Version::parse("0.9.0").unwrap();
        let ten = Version::parse("0.10.0").unwrap();
        assert!(ten > nine);
    }

    #[test]
    fn an_unreachable_server_is_never_reported_as_up_to_date() {
        let installed = Version::parse("0.1.87").unwrap();
        assert_eq!(check(installed, Err(())), Check::Unreachable);
        assert_eq!(check(installed, Ok(None)), Check::UpToDate(installed));
        let newer = Version::parse("0.2.0").unwrap();
        assert_eq!(check(installed, Ok(Some(newer))), Check::Available(newer));
        assert_eq!(
            check(installed, Ok(Some(installed))),
            Check::UpToDate(installed)
        );
    }

    #[test]
    fn a_correctly_signed_stable_manifest_is_accepted() {
        let json = manifest_json("0.2.0", "stable");
        let (key, signature) = signed(&json);
        let manifest = Trust::pinned(key)
            .verify_manifest(json.as_bytes(), &signature)
            .unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.assets.len(), 1);
    }

    #[test]
    fn a_tampered_manifest_is_refused() {
        let json = manifest_json("0.2.0", "stable");
        let (key, signature) = signed(&json);
        let tampered = json.replace("0.2.0", "0.9.9");
        assert_eq!(
            Trust::pinned(key).verify_manifest(tampered.as_bytes(), &signature),
            Err(Error::BadSignature)
        );
    }

    #[test]
    fn a_manifest_signed_by_another_key_is_refused() {
        let json = manifest_json("0.2.0", "stable");
        let (_, signature) = signed(&json);
        let other = SigningKey::from_bytes(&[9u8; 32])
            .verifying_key()
            .to_bytes();
        assert_eq!(
            Trust::pinned(other).verify_manifest(json.as_bytes(), &signature),
            Err(Error::BadSignature)
        );
    }

    #[test]
    fn without_a_pinned_key_nothing_is_accepted() {
        let json = manifest_json("0.2.0", "stable");
        let (_, signature) = signed(&json);
        assert_eq!(
            Trust::unconfigured().verify_manifest(json.as_bytes(), &signature),
            Err(Error::NoPinnedKey)
        );
    }

    #[test]
    fn experimental_channels_and_versions_are_refused_even_when_signed() {
        let beta = manifest_json("0.2.0", "beta");
        let (key, signature) = signed(&beta);
        assert_eq!(
            Trust::pinned(key).verify_manifest(beta.as_bytes(), &signature),
            Err(Error::WrongChannel("beta".into()))
        );
        let prerelease = manifest_json("0.2.0-rc1", "stable");
        let (key, signature) = signed(&prerelease);
        assert!(matches!(
            Trust::pinned(key).verify_manifest(prerelease.as_bytes(), &signature),
            Err(Error::NotStable(_))
        ));
    }

    #[test]
    fn sha256_matches_the_standard_test_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_download_must_match_its_size_and_hash() {
        let asset = Asset {
            name: "JAYU-OS-Setup.exe".into(),
            url: String::new(),
            size: 3,
            sha256: sha256_hex(b"abc"),
        };
        assert!(verify_asset(&asset, b"abc").is_ok());
        assert_eq!(
            verify_asset(&asset, b"abcd"),
            Err(Error::WrongSize(asset.name.clone()))
        );
        assert_eq!(
            verify_asset(&asset, b"xyz"),
            Err(Error::WrongHash(asset.name.clone()))
        );
    }

    #[test]
    fn parses_hex_public_keys_strictly() {
        let good = "07".repeat(32);
        assert_eq!(parse_public_key(&good).unwrap(), [7u8; 32]);
        assert_eq!(parse_public_key("abc"), Err(Error::BadKey));
        assert_eq!(parse_public_key(&"zz".repeat(32)), Err(Error::BadKey));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod offer_tests {
    use super::*;

    fn manifest(version: &str, names: &[&str]) -> Manifest {
        Manifest {
            version: version.into(),
            channel: "stable".into(),
            assets: names
                .iter()
                .map(|name| Asset {
                    name: (*name).into(),
                    url: format!(
                        "https://github.com/jayu123-lab/JAYU-OS/releases/download/v{version}/{name}"
                    ),
                    size: 3,
                    sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                        .into(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_newer_manifest_for_its_own_tag_is_offered() {
        let installed = Version::parse("0.1.87").unwrap();
        let found = manifest("0.1.88", &["JAYU.OS_0.1.88_x64-setup.exe"]);
        assert_eq!(
            offered_version(installed, &found, "v0.1.88"),
            Ok(Some(Version::parse("0.1.88").unwrap()))
        );
    }

    #[test]
    fn the_same_or_an_older_version_is_not_offered() {
        let installed = Version::parse("0.1.87").unwrap();
        let same = manifest("0.1.87", &["JAYU.OS_0.1.87_x64-setup.exe"]);
        assert_eq!(offered_version(installed, &same, "v0.1.87"), Ok(None));
    }

    #[test]
    fn a_manifest_for_another_tag_is_refused() {
        let installed = Version::parse("0.1.87").unwrap();
        let found = manifest("0.1.88", &["JAYU.OS_0.1.88_x64-setup.exe"]);
        assert!(offered_version(installed, &found, "v0.1.90").is_err());
    }

    #[test]
    fn exactly_one_safe_installer_is_accepted() {
        let one = manifest("0.1.88", &["JAYU.OS_0.1.88_x64-setup.exe", "notes.txt"]);
        assert_eq!(
            installer_of(&one).unwrap().name,
            "JAYU.OS_0.1.88_x64-setup.exe"
        );
        let two = manifest("0.1.88", &["a-setup.exe", "b-setup.exe"]);
        assert!(installer_of(&two).is_err());
        let none = manifest("0.1.88", &["notes.txt"]);
        assert!(installer_of(&none).is_err());
        let escaping = manifest("0.1.88", &["../evil-setup.exe"]);
        assert!(installer_of(&escaping).is_err());
    }
}
