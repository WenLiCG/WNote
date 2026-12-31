#requires -Version 7.2
<#
.SYNOPSIS
运行 WNote 常规测试，构建并校验 Windows x64 发行包。
.EXAMPLE
pwsh -NoProfile -File .\tools\build.ps1 -Offline
.DESCRIPTION
默认优先使用 %LOCALAPPDATA%\Codex\TreeNotes-P0，其余环境从 PATH 查找
Rust GNU x64 和 LLVM-MinGW。-Offline 需要本地依赖齐全，-Benchmark 追加 release 性能用例。
#>
[CmdletBinding()]
param(
    [string]$ToolchainRoot,
    [string]$LlvmMingw,
    [switch]$Benchmark,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$saved = @{}
foreach ($key in 'PATH', 'RUSTUP_HOME', 'CARGO_HOME', 'CARGO_TARGET_DIR', 'RUSTUP_AUTO_INSTALL') {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key)
}
if (!$ToolchainRoot -and !$LlvmMingw -and $env:LOCALAPPDATA) {
    $local = Join-Path $env:LOCALAPPDATA 'Codex/TreeNotes-P0'
    if (Test-Path -LiteralPath $local -PathType Container) { $ToolchainRoot = $local }
}
if ($ToolchainRoot) { $ToolchainRoot = (Resolve-Path -LiteralPath $ToolchainRoot).Path }
if ($LlvmMingw) { $LlvmMingw = (Resolve-Path -LiteralPath $LlvmMingw).Path }

$savedOutputEncoding = [Console]::OutputEncoding
Push-Location -LiteralPath $root
try {
    # Cargo emits UTF-8 JSON even when Windows uses a legacy console code page.
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $flags = @('--locked')
    if ($Offline) {
        $flags += '--offline'
        $env:RUSTUP_AUTO_INSTALL = '0'
    }
    if ($ToolchainRoot) {
        $env:RUSTUP_HOME = Join-Path $ToolchainRoot 'rustup'
        $env:CARGO_HOME = Join-Path $ToolchainRoot 'cargo'
        $env:CARGO_TARGET_DIR = Join-Path $ToolchainRoot 'target'
        $env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH
        $pinned = Join-Path $ToolchainRoot 'llvm-mingw-20261215-ucrt-x86_64'
        if (!$LlvmMingw -and (Test-Path -LiteralPath $pinned -PathType Container)) { $LlvmMingw = $pinned }
    }
    if ($LlvmMingw) {
        $bin = (Resolve-Path -LiteralPath (Join-Path $LlvmMingw 'bin')).Path
        $env:PATH = "$bin;$env:PATH"
    } else {
        $clang = Get-Command x86_64-w64-mingw32-clang -CommandType Application
        $LlvmMingw = Split-Path -Parent (Split-Path -Parent $clang.Source)
    }
    Get-Command cargo,rustc,windres,llvm-ar,x86_64-w64-mingw32-clang -CommandType Application | Out-Null
    $rust = rustc -vV
    if ($LASTEXITCODE -or $rust -notcontains 'host: x86_64-pc-windows-gnu') { throw 'Use Rust x86_64-pc-windows-gnu.' }
    $meta = cargo metadata @flags --format-version 1 --no-deps
    if ($LASTEXITCODE) { throw 'Cannot read package metadata' }
    $pkg = ($meta | ConvertFrom-Json).packages | Where-Object name -EQ wnote
    if (!$pkg -or $pkg.manifest_path -ne (Join-Path $root 'Cargo.toml')) { throw 'Unexpected package' }

    cargo test @flags | Out-Host
    if ($LASTEXITCODE) { throw 'Tests failed' }
    if ($Benchmark) {
        # The Windows/Worker integration test requires cloud/test/desktop.mjs.
        cargo test @flags --release -- --include-ignored --skip remote::interop::desktop_worker_roundtrip --test-threads 1 --nocapture | Out-Host
        if ($LASTEXITCODE) { throw 'Release checks failed' }
    }
    # Accept the executable reported by this invocation, including Cargo cache hits.
    $messages = cargo build @flags --release --bin wnote --message-format=json-render-diagnostics
    if ($LASTEXITCODE) { throw 'Build failed' }
    $events = $messages | ConvertFrom-Json
    $artifacts = @($events | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.package_id -eq $pkg.id -and
        $_.target.name -eq 'wnote' -and $_.executable
    })
    if ($events[-1].reason -ne 'build-finished' -or !$events[-1].success -or $artifacts.Count -ne 1) {
        throw 'Cargo did not confirm a unique WNote executable'
    }
    & "$PSScriptRoot/package.ps1" -Binary $artifacts[0].executable -Version $pkg.version -LlvmMingw $LlvmMingw
} finally {
    [Console]::OutputEncoding = $savedOutputEncoding
    Pop-Location
    foreach ($key in $saved.Keys) {
        if ($null -eq $saved[$key]) { Remove-Item -LiteralPath "Env:$key" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
    }
}
