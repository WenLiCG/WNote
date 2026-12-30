#requires -Version 7.2
[CmdletBinding()]
param([string]$ToolchainRoot, [string]$LlvmMingw, [switch]$Benchmark)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    if ($ToolchainRoot) {
        $env:RUSTUP_HOME = Join-Path $ToolchainRoot 'rustup'
        $env:CARGO_HOME = Join-Path $ToolchainRoot 'cargo'
        $env:CARGO_TARGET_DIR = Join-Path $ToolchainRoot 'target'
        $env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH
        if (!$LlvmMingw) {
            $LlvmMingw = Join-Path $ToolchainRoot 'llvm-mingw-20261215-ucrt-x86_64'
        }
    }
    if (!$LlvmMingw) { $LlvmMingw = Split-Path -Parent (Split-Path -Parent (Get-Command x86_64-w64-mingw32-clang).Source) }
    $env:PATH = (Join-Path $LlvmMingw 'bin') + ';' + $env:PATH
    if (!(rustc -vV | Select-String 'host: x86_64-pc-windows-gnu')) { throw 'Use Rust x86_64-pc-windows-gnu.' }
    Get-Command windres,llvm-ar,x86_64-w64-mingw32-clang -ErrorAction Stop | Out-Null
    cargo test --locked
    if ($LASTEXITCODE) { throw 'Tests failed' }
    if ($Benchmark) {
        cargo test --locked --release -- --include-ignored --test-threads 1 --nocapture
        if ($LASTEXITCODE) { throw 'Release checks failed' }
    }
    cargo build --locked --release
    if ($LASTEXITCODE) { throw 'Build failed' }
    $dist = Join-Path $root 'dist'
    $null = New-Item -ItemType Directory -Path $dist -Force
    $binary = Join-Path ($env:CARGO_TARGET_DIR ?? (Join-Path $root 'target')) 'release/qinote.exe'
    Copy-Item -LiteralPath $binary, 'README.md', 'THIRD_PARTY.md', '验证记录.md' -Destination $dist
    & ./tools/licenses.ps1 -LlvmMingw $LlvmMingw
    Get-FileHash -LiteralPath (Join-Path $dist 'qinote.exe')
} finally { Pop-Location }
