# JAYU OS updates

Updates come only from `jayu123-lab/JAYU-OS` (GitHub Releases). Nothing is
installed unless it is verified in this order:

1. `manifest.json` carries a valid Ed25519 signature (`manifest.json.sig`)
   made with the release key. Only the public key is pinned in the program
   (`RELEASE_PUBLIC_KEY` in `apps/settings/src-tauri/src/updater.rs`).
2. The manifest is for the release tag, its channel is `stable`, and it names
   exactly one `-setup.exe` installer with a plain file name.
3. The installer's size and SHA-256 match the manifest before anything runs.

Until `RELEASE_PUBLIC_KEY` is set, updates are off: no request leaves the
machine and checks report an error, never "up to date".

## One-time key setup (on your machine, never in the repository)

The private key is a 32-byte seed kept as 64 hex digits in a file outside the
repository, for example `C:\Users\<you>\jayu-release-key.txt`. Never commit it,
never upload it to GitHub, never put it in a ZIP or artifact.

Generate it with any tool that prints 32 random bytes as hex, for example in
PowerShell:

    -join ((1..32) | ForEach-Object { '{0:x2}' -f (Get-Random -Maximum 256) }) | Set-Content C:\Users\<you>\jayu-release-key.txt

Then print the public key and paste it into `RELEASE_PUBLIC_KEY`:

    cargo run -p norbanner-update --bin sign-release -- public C:\Users\<you>\jayu-release-key.txt

## Publishing a release

1. Build the installer (CI artifact `jayu-os-orion-win-x64`, file `*-setup.exe`).
2. Create `manifest.json`, naming the installer as GitHub will publish it
   (spaces become dots):

       cargo run -p norbanner-update --bin sign-release -- manifest 0.1.88 <installer.exe> manifest.json

3. Sign it:

       cargo run -p norbanner-update --bin sign-release -- sign C:\Users\<you>\jayu-release-key.txt manifest.json manifest.json.sig

4. Create tag `v0.1.88` and a release with the installer, `manifest.json` and
   `manifest.json.sig`. The version must be higher than the installed one.

## Private repository access

While the repository is private, the app needs a read-only token. Run
`scripts/store-update-token.ps1` once on the PC; it encrypts the token for your
Windows account. The token never goes into the repository or the chat.

## Recovery

Before installing, the data folder `%APPDATA%\JAYU OS` is copied to
`%APPDATA%\JAYU OS-update\backup`. If the installer fails, the copy is put back.
If the process is killed mid-install, the next start of Settings restores it.
