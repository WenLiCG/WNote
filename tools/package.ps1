#requires -Version 7.2
# Internal release step. tools/build.ps1 supplies the tested Cargo artifact.
using namespace System.IO
using namespace System.IO.Compression
using namespace System.Security.Cryptography

[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$LlvmMingw
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'

function Test-WNoteBinary([string]$Path, [string]$ExpectedVersion, [byte[]]$Bytes) {
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    if ($ExpectedVersion -notmatch '^\d+\.\d+\.\d+$' -or $info.ProductVersion -ne $ExpectedVersion -or
        $info.FileVersion -ne $ExpectedVersion -or $info.OriginalFilename -cne 'WNote.exe' -or
        $info.ProductName -cne 'WNote' -or $info.FileDescription -cne 'WNote') {
        throw "Expected WNote $ExpectedVersion, found $($info.ProductName) $($info.ProductVersion)"
    }
    $pe = [BitConverter]::ToInt32($Bytes, 0x3C)
    if ([BitConverter]::ToUInt16($Bytes, 0) -ne 0x5A4D -or
        [BitConverter]::ToUInt32($Bytes, $pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($Bytes, $pe + 4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($Bytes, $pe + 24) -ne 0x20B -or
        [BitConverter]::ToUInt16($Bytes, $pe + 92) -ne 2) {
        throw 'Expected a Windows x64 GUI executable'
    }
}

function New-WNoteArchive([Collections.IDictionary]$Files) {
    $buffer = [MemoryStream]::new()
    try {
        $zip = [ZipArchive]::new($buffer, [ZipArchiveMode]::Create, $true)
        try {
            foreach ($key in $Files.Keys) {
                if (!$Files[$key].Length) { throw "Empty release file: $key" }
                $stream = $zip.CreateEntry($key).Open()
                try { $stream.Write($Files[$key], 0, $Files[$key].Length) }
                finally { $stream.Dispose() }
            }
        } finally { $zip.Dispose() }

        $buffer.Position = 0
        $zip = [ZipArchive]::new($buffer, [ZipArchiveMode]::Read, $true)
        try {
            if ($zip.Entries.Count -ne $Files.Count) { throw 'Unexpected archive contents' }
            foreach ($key in $Files.Keys) {
                $stream = $zip.GetEntry($key).Open()
                try { $actual = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
                finally { $stream.Dispose() }
                if ($actual -ne [Convert]::ToHexString([SHA256]::HashData([byte[]]$Files[$key]))) {
                    throw "Archive verification failed: $key"
                }
            }
        } finally { $zip.Dispose() }
        return ,$buffer.ToArray()
    } finally { $buffer.Dispose() }
}

function Write-WNoteArtifact([string]$Path, [byte[]]$Bytes) {
    $hash = [Convert]::ToHexString([SHA256]::HashData($Bytes))
    if ([File]::Exists($Path) -and (Get-FileHash -LiteralPath $Path).Hash -eq $hash) { return }
    [void][Directory]::CreateDirectory([Path]::GetDirectoryName($Path))
    $temp = "$Path.$([Guid]::NewGuid().ToString('N')).tmp"
    try {
        [File]::WriteAllBytes($temp, $Bytes)
        if ((Get-FileHash -LiteralPath $temp).Hash -ne $hash) { throw "Write verification failed: $Path" }
        [File]::Move($temp, $Path, $true)
    } finally {
        if ([File]::Exists($temp)) { Remove-Item -LiteralPath $temp }
    }
}

$files = [ordered]@{ 'WNote.exe' = [File]::ReadAllBytes($Binary) }
Test-WNoteBinary $Binary $Version $files['WNote.exe']
# Never enumerate dist. A portable user library, old releases or QA files may be there.
foreach ($name in 'README.md', 'THIRD_PARTY.md', '验证记录.md') {
    $files[$name] = [File]::ReadAllBytes((Join-Path $root $name))
}
$files['cloud/README.md'] = [File]::ReadAllBytes((Join-Path $root 'cloud/README.md'))
$notices = & "$PSScriptRoot/licenses.ps1" -LlvmMingw $LlvmMingw -CollectOnly
foreach ($name in $notices.Keys) { $files["licenses/$name"] = $notices[$name] }
if (![Linq.Enumerable]::SequenceEqual($files['THIRD_PARTY.md'], $files['licenses/THIRD_PARTY.md'])) {
    throw 'Third-party notices changed during packaging'
}
$archive = New-WNoteArchive $files
$zipPath = Join-Path $dist "WNote-$Version-win-x64.zip"
# Keep an open workspace and its matching documents intact. Never restart a user's app.
$output = $dist
$active = @(Get-Process -Name WNote,QiNote -ErrorAction SilentlyContinue | ForEach-Object { $_.Path } | Where-Object { $_ })
# A previous version may run from a versioned subdirectory as well.
if ([File]::Exists((Join-Path $dist 'qinote.exe')) -or
    ($active | Where-Object { $_.StartsWith("$dist\", [StringComparison]::OrdinalIgnoreCase) })) {
    $output = Join-Path $dist "WNote-$Version-win-x64"
    if ($active -contains (Join-Path $output 'WNote.exe')) {
        $fingerprint = [Convert]::ToHexString([SHA256]::HashData($files['WNote.exe'])).Substring(0,12)
        $output = "$output-$fingerprint"
    }
    Write-Warning "检测到旧版或运行中的程序，已保留。新文件输出到 $output 。请先用 Ctrl+Q 退出旧版再启动新程序。"
}
Write-WNoteArtifact $zipPath $archive
foreach ($key in $files.Keys) { Write-WNoteArtifact (Join-Path $output $key) $files[$key] }
Write-Host "WNote $Version - $($files.Count) files verified."
Get-FileHash -LiteralPath (Join-Path $output 'WNote.exe'), $zipPath
