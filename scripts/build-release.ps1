# 公開用のビルドでは、依存ライブラリのデバッグ文字列にもユーザーのパスを残さない。
[CmdletBinding()]
param([switch] $AppOnly, [switch] $Offline, [switch] $SignUpdate)
$ErrorActionPreference = 'Stop'
if ($AppOnly -and $SignUpdate) { throw 'Signing requires a setup build.' }
$root = Split-Path -Parent $PSScriptRoot
$previous = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $flags = @('-C', 'target-feature=+crt-static', '-C', 'link-arg=/PDBALTPATH:%_PDB%',
        "--remap-path-prefix=$HOME=~", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=.")
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $options = @('build', '--locked', '--release', '--target-dir', 'target')
    if ($Offline) { $options += '--offline' }
    & cargo @options
    if ($LASTEXITCODE -ne 0) { throw 'CursorFlow build failed.' }
    $exe = Join-Path $root 'target\release\CursorFlow.exe'
    $bytes = [IO.File]::ReadAllBytes($exe)
    foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
        $decoded = $encoding.GetString($bytes).Replace('/', '\')
        foreach ($path in @($root, $HOME, $cargoHome)) {
            if ($decoded.IndexOf($path, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 'Local build path detected in CursorFlow.exe.'
            }
        }
    }
    Get-FileHash -LiteralPath $exe -Algorithm SHA256
    if (-not $AppOnly) {
        & (Join-Path $root 'installer\build.ps1')
        if ($SignUpdate) { & (Join-Path $PSScriptRoot 'sign-update.ps1') }
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
