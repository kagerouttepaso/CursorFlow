# 公開鍵だけをGitに置く。秘密鍵はリリース担当者のWindowsユーザーの鍵ストアに保持する。
[CmdletBinding()]
param([switch]$Initialize)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$keyName = 'CursorFlow.Release.v1'
$public = Join-Path $root 'assets/update-key.hex'
$crypto = [System.Security.Cryptography.CngKey]
if ($Initialize) {
    if (Test-Path -LiteralPath $public) { throw 'The update key is already pinned.' }
    if (!$crypto::Exists($keyName)) {
        $options = [Security.Cryptography.CngKeyCreationParameters]::new()
        $options.ExportPolicy = [Security.Cryptography.CngExportPolicies]::AllowExport
        $crypto::Create([Security.Cryptography.CngAlgorithm]::ECDsaP256, $keyName, $options).Dispose()
    }
}
$key = $crypto::Open($keyName)
try {
    $blob = $key.Export([Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
    $hex = [Convert]::ToHexString($blob)
    if ($Initialize) {
        Set-Content -LiteralPath $public -Value $hex -Encoding ascii
        return
    }
    if ($hex -cne (Get-Content -LiteralPath $public -Raw).Trim()) { throw 'Wrong release key.' }
    $version = (Get-Item -LiteralPath "$root/target/release/CursorFlow.exe").VersionInfo.ProductVersion
    $setup = "$root/target/release/CursorFlow-Setup-$version.exe"
    if ((Get-Item -LiteralPath $setup).VersionInfo.ProductVersion -ne $version) { throw 'Wrong setup version.' }
    $log = (Get-Content -LiteralPath "$root/CHANGELOG.md" -Raw -Encoding utf8)
    $log = $log -replace "\x0D", ""
    $section = ($log -split '(?m)^## v', 3)[1] -split "\x0A", 2
    if ($section[0].Trim() -ne $version) { throw 'Missing release notes for this version.' }
    $notes = $section[1].Trim()
    if (!$notes -or $notes.Length -gt 1800) { throw 'Provide 1 to 1800 characters of release notes.' }
    $payload = [ordered]@{
        version = $version
        sha256 = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
        notes = $notes
    } | ConvertTo-Json -Compress
    $signer = [Security.Cryptography.ECDsaCng]::new($key)
    $data = [Text.Encoding]::UTF8.GetBytes($payload)
    $algorithm = [Security.Cryptography.HashAlgorithmName]::SHA256
    $signature = $signer.SignData($data, $algorithm)
    if ($signature.Length -ne 64 -or !$signer.VerifyData($data, $signature, $algorithm)) { throw 'Signing failed.' }
    $out = "$root/target/release/CursorFlow-Update.json"
    $manifest = [ordered]@{ payload = $payload; signature = [Convert]::ToHexString($signature) }
    [IO.File]::WriteAllText($out, ($manifest | ConvertTo-Json -Compress))
    Get-FileHash -LiteralPath $out
} finally {
    if ($signer) { $signer.Dispose() }
    $key.Dispose()
}
