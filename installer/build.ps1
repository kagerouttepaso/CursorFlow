# CursorFlow の Release ビルドを、管理者権限不要のセットアップにまとめる。
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$manifest = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw -Encoding utf8
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$') {
    throw 'Cannot read the package version from Cargo.toml.'
}
$version = $Matches[1]
$release = Join-Path $target 'release'
$app = Join-Path $release 'CursorFlow.exe'
$setup = Join-Path $release "CursorFlow-Setup-$version.exe"
foreach ($file in @($app, (Join-Path $root 'THIRD-PARTY-NOTICES.txt'))) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
        throw "Missing input: $file"
    }
}

# コンパイラはプロジェクトの target にだけ展開する。システムへのインストールは不要。
$archive = Join-Path $target 'nsis-3.13.zip'
$expected = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) {
    $url = 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip'
    $download = "$archive.download"
    # SourceForge はブラウザー扱いのクライアントに ZIP ではなく案内ページを返す。
    & curl.exe --fail --silent --show-error --location --proto '=https' --output $download $url
    if ($LASTEXITCODE -ne 0) {
        throw "NSIS download failed with exit code $LASTEXITCODE."
    }
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $expected) {
        throw "NSIS checksum mismatch: $download"
    }
    Move-Item -LiteralPath $download -Destination $archive
}
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
    throw "NSIS checksum mismatch: $archive"
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$tools = Join-Path $target 'installer-tools'
$compiler = Join-Path $tools 'nsis-3.13\makensis.exe'
if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) {
    [System.IO.Compression.ZipFile]::ExtractToDirectory($archive, $tools)
}
& $compiler /V2 /WX /NOCONFIG /INPUTCHARSET UTF8 "/DVERSION=$version" (Join-Path $PSScriptRoot 'CursorFlow.nsi')
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $setup -PathType Leaf)) {
    throw "NSIS failed with exit code $LASTEXITCODE."
}
Get-FileHash -LiteralPath $setup -Algorithm SHA256
