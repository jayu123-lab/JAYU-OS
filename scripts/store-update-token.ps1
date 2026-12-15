# Stores a read-only GitHub token for JAYU OS updates on THIS Windows account.
# The token is encrypted with DPAPI (only this user can read it) and kept in
# %APPDATA%\JAYU OS\update-token.bin, outside the repository.
# Create a fine-grained token with "Contents: Read" on jayu123-lab/JAYU-OS only.

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
$secure = Read-Host 'Paste the read-only GitHub token' -AsSecureString
$ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
try {
    $plain = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr)
    $bytes = [Text.Encoding]::UTF8.GetBytes($plain)
    $protected = [Security.Cryptography.ProtectedData]::Protect(
        $bytes, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser)
} finally {
    [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr)
}
$folder = Join-Path $env:APPDATA 'JAYU OS'
New-Item -ItemType Directory -Force -Path $folder | Out-Null
[IO.File]::WriteAllBytes((Join-Path $folder 'update-token.bin'), $protected)
Write-Host 'Token stored for this Windows account.'
