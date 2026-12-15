//! Signs a JAYU OS release on the machine that keeps the release key. The key
//! never goes into the repository, GitHub, a ZIP or an artifact.
//!
//!   sign-release public   <key-file>
//!   sign-release manifest <version> <installer> <manifest-out>
//!   sign-release sign     <key-file> <manifest> <signature-out>
//!
//! The key file holds the 32-byte seed as 64 hexadecimal digits. `public`
//! prints the public half: the one value that goes into the program.

use std::{env, fs, path::Path, process::ExitCode};

use norbanner_update::{Version, public_key_of, sha256_hex, sign_manifest};

const REPOSITORY: &str = "jayu123-lab/JAYU-OS";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sign-release: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["public", key] => Ok(hex(&public_key_of(&read_seed(key)?))),
        ["manifest", version, installer, out] => make_manifest(version, installer, out),
        ["sign", key, manifest, out] => {
            let bytes = fs::read(manifest).map_err(|error| format!("{manifest}: {error}"))?;
            let signature = sign_manifest(&read_seed(key)?, &bytes);
            fs::write(out, signature).map_err(|error| format!("{out}: {error}"))?;
            Ok(format!("signed {manifest}"))
        }
        _ => Err("usage: public <key> | manifest <version> <installer> <out> | sign <key> <manifest> <out>".into()),
    }
}

/// Writes the manifest for one installer: its name, size, SHA-256 and the
/// release address it is published at. The version must be stable.
fn make_manifest(version: &str, installer: &str, out: &str) -> Result<String, String> {
    Version::parse(version).map_err(|error| error.to_string())?;
    let version = version.trim_start_matches('v');
    let bytes = fs::read(installer).map_err(|error| format!("{installer}: {error}"))?;
    // GitHub turns the spaces of an uploaded file name into dots: the name
    // in the manifest must be the one the release will carry.
    let name = Path::new(installer)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the installer has no file name")?
        .replace(' ', ".");
    let manifest = serde_json::json!({
        "version": version,
        "channel": "stable",
        "assets": [{
            "name": name,
            "url": format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{name}"),
            "size": bytes.len(),
            "sha256": sha256_hex(&bytes),
        }],
    });
    let text = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    fs::write(out, text).map_err(|error| format!("{out}: {error}"))?;
    Ok(format!("wrote {out} for v{version}"))
}

fn read_seed(path: &str) -> Result<[u8; 32], String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let digits = text.trim();
    if digits.len() != 64 {
        return Err(format!("{path}: the key must be 64 hexadecimal digits"));
    }
    let mut seed = [0u8; 32];
    for (n, byte) in seed.iter_mut().enumerate() {
        let pair = digits.get(n * 2..n * 2 + 2).ok_or("the key is malformed")?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| "the key is not hexadecimal")?;
    }
    Ok(seed)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
