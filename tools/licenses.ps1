#requires -Version 7.2
# Build the Windows x64 distribution's notices from the locked tree, offline.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$LlvmMingw, [switch]$CollectOnly)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'dist/licenses'
$antheia = Join-Path $root 'third_party/antheia'
$target = 'x86_64-pc-windows-gnu'
$registry = Join-Path ($env:CARGO_HOME ?? (Join-Path $HOME '.cargo')) 'registry/src'
$indices = @(Get-ChildItem -LiteralPath $registry -Directory -Filter 'index.crates.io-*')
$sysroot = rustc --print sysroot
if ($LASTEXITCODE) { throw 'Cannot find the active Rust toolchain' }
$rust = Join-Path $sysroot 'share/doc/rust'
$mingw = Join-Path (Resolve-Path -LiteralPath $LlvmMingw).Path 'x86_64-w64-mingw32/share/mingw32'

# Collect before publishing. Do not mirror complete source, cargo or toolchain directories.
$files = [ordered]@{}
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$files['THIRD_PARTY.md'] = [IO.File]::ReadAllBytes((Join-Path $root 'THIRD_PARTY.md'))
$docs = @(
    'LICENSE', 'NOTICE', 'THIRD-PARTY-NOTICES.html',
    'vendor/WINC-LICENSE', 'vendor/WINC-NOTICE', 'vendor/UPSTREAM.md',
    'vendor/cpui/LICENSE', 'vendor/cpui/NOTICE', 'vendor/cpui/UPSTREAM.md', 'vendor/cpui/PATCH.md'
)
foreach ($name in 'cpui', 'cpui-icons', 'cpui-render') {
    $docs += "vendor/cpui/$name/LICENSE", "vendor/cpui/$name/NOTICE"
}
foreach ($file in $docs) {
    $files["antheia/$file"] = [IO.File]::ReadAllBytes((Join-Path $antheia $file))
}
$files['rust/COPYRIGHT-library.html'] = [IO.File]::ReadAllBytes((Join-Path $rust 'COPYRIGHT-library.html'))
foreach ($file in Get-ChildItem -LiteralPath (Join-Path $rust 'licenses') -File -Filter '*.txt') {
    $files["rust/licenses/$($file.Name)"] = [IO.File]::ReadAllBytes($file.FullName)
}
if (!$files.Contains('rust/licenses/Apache-2.0.txt')) { throw 'Rust license texts not found' }
$files['llvm-mingw/LICENSE.TXT'] = [IO.File]::ReadAllBytes((Join-Path $LlvmMingw 'LICENSE.TXT'))
foreach ($file in 'COPYING.MinGW-w64-runtime.txt', 'COPYING.MinGW-w64.txt', 'COPYING.winpthreads.txt') {
    $files["llvm-mingw/$file"] = [IO.File]::ReadAllBytes((Join-Path $mingw $file))
}

$tree = cargo tree --locked --offline -e normal --target $target --manifest-path (Join-Path $root 'Cargo.toml') --prefix none --format '{p}|{l}'
if ($LASTEXITCODE -or $tree[0] -notmatch '^qinote v') { throw 'Cannot read the locked QiNote dependency tree' }

$packages = [Collections.Generic.List[string]]::new()
$packages.Add("package`tversion`tlicense`tdocuments")
$bundle = [Text.StringBuilder]::new()
$vendorCount = 0
$seen = @{}
foreach ($line in ($tree | Sort-Object -CaseSensitive)) {
    if ($line -eq $tree[0]) { continue }
    if ($line -notmatch '^([\w-]+) v([\w.+-]+)(.*?)\|(.+?)(?: \(\*\))?$') {
        throw "Unrecognized package or missing license: $line"
    }
    $name, $version, $origin, $license = $Matches[1], $Matches[2], $Matches[3], $Matches[4]
    $id = "$name v$version"
    if ($seen.ContainsKey($id)) {
        if ($seen[$id] -ne "$origin|$license") { throw "Ambiguous package: $id" }
        continue
    }
    $seen[$id] = "$origin|$license"
    $row = "$name`t$version`t$license`t"
    if ($origin -and $origin -ne ' (proc-macro)') {
        if (!$origin.Contains($antheia) -or $license -ne 'Apache-2.0') { throw "Review source for $id" }
        $ref = switch -Regex ($name) {
            '^antheia-' { 'antheia/LICENSE, antheia/NOTICE, antheia/THIRD-PARTY-NOTICES.html' }
            '^winc-'    { 'antheia/vendor/WINC-LICENSE, antheia/vendor/WINC-NOTICE' }
            '^cpui'     { "antheia/vendor/cpui/$name/LICENSE, antheia/vendor/cpui/$name/NOTICE" }
            default     { throw "Unmapped local package: $id" }
        }
        $packages.Add($row + $ref)
        $vendorCount++
        continue
    }

    # Check each locked source on every run, avoiding per-file provider lookups.
    $dirs = @(foreach ($idx in $indices) {
        $candidate = [IO.Path]::Combine($idx.FullName, "$name-$version")
        if ([IO.Directory]::Exists($candidate)) { $candidate }
    })
    if ($dirs.Count -ne 1) { throw "Cannot identify a unique cached source for $id" }
    $dir = $dirs[0]
    $entry = [ordered]@{}
    foreach ($path in [IO.Directory]::GetFiles($dir) | Sort-Object) {
        $label = [IO.Path]::GetFileName($path)
        if ($label -match '^(?:UNLICEN[CS]E|LICEN[CS]E|COPYRIGHT|COPYING|AUTHORS|NOTICE|CREDITS|PATENTS)(?:[.-]|$)') {
            $entry[$label] = [IO.File]::ReadAllText($path, $utf8)
        }
    }
    $ref = 'crates.txt'
    if ($name -in 'accesskit', 'accesskit_consumer', 'accesskit_windows', 'accesskit_winit') {
        $vcs = Get-Content -LiteralPath (Join-Path $dir '.cargo_vcs_info.json') -Raw | ConvertFrom-Json
        if ($vcs.git.sha1 -ne 'f3026222559c7f5f46d8f25cb7404de68eb149f0') { throw 'Review the AccessKit appendix for this update' }
        $copyright = Get-ChildItem -LiteralPath (Join-Path $dir 'src') -Recurse -Filter '*.rs' -File |
            Select-String -Pattern '^// Copyright ' | Select-Object -ExpandProperty Line -Unique | Sort-Object
        $entry['Source headers'] = $copyright -join "`n"
        $ref += ', antheia/LICENSE, THIRD_PARTY.md'
    } elseif (!($entry.Keys -match '^(?:UN)?LICEN[CS]E|^COPYING')) {
        throw "Missing license text: $id"
    }
    if ($name -eq 'libsqlite3-sys') {
        $header = (Get-Content -LiteralPath (Join-Path $dir 'sqlite3/sqlite3.c') -TotalCount 55) -join "`n"
        $entry['SQLite amalgamation'] = [regex]::Match($header, '(?s)^/\*.*?\*/').Value
        $entry['SQLite public domain dedication'] = [regex]::Match($header, '(?s)/\*\s+\*\* \d{4} .*?The author disclaims copyright.*?\*/').Value
    }
    if ($name -eq 'tracing-core') {
        $entry['src/spin/LICENSE'] = [IO.File]::ReadAllText((Join-Path $dir 'src/spin/LICENSE'), $utf8)
    }
    if ($name -in 'color_quant', 'image') {
        $file = if ($name -eq 'image') { 'src/codecs/jpeg/transform.rs' } else { 'src/lib.rs' }
        $header = [regex]::Match([IO.File]::ReadAllText((Join-Path $dir $file), $utf8), '(?s)^/\*.*?\*/').Value
        if ($header -notmatch 'Independent JPEG Group|1994 Anthony Dekker') { throw "Review header in $id" }
        $entry["$file (notice)"] = $header
    }
    [void]$bundle.AppendLine("=== $id | $license ===")
    foreach ($label in $entry.Keys) {
        if ([string]::IsNullOrWhiteSpace($entry[$label])) { throw "Empty notice: $id $label" }
        [void]$bundle.AppendLine("`n--- $label ---").AppendLine($entry[$label])
    }
    [void]$bundle.AppendLine()
    $packages.Add($row + $ref)
}

$files['packages.tsv'] = $utf8.GetBytes(($packages -join "`n") + "`n")
$text = $bundle.ToString()
$files['crates.txt'] = $utf8.GetBytes($text)
$rows = @($utf8.GetString($files['packages.tsv']) | ConvertFrom-Csv -Delimiter "`t")
if ($rows.Count -ne $seen.Count -or !$rows.Count) { throw 'Package inventory mismatch' }
foreach ($row in $rows) {
    foreach ($doc in $row.documents -split ', ') {
        if (!$files.Contains($doc)) { throw "Missing $doc for $($row.package)" }
    }
    if ($row.documents.Contains('crates.txt') -and !$text.Contains("=== $($row.package) v$($row.version) | $($row.license) ===")) {
        throw "Missing text for $($row.package)"
    }
}
foreach ($key in $files.Keys) {
    if (!$files[$key].Length) { throw "Empty document: $key" }
}
Write-Host "$target - $($rows.Count) packages ($vendorCount local, $($rows.Count - $vendorCount) registry), $($files.Count) documents verified."
if ($CollectOnly) { return $files }
foreach ($key in $files.Keys) {
    $path = Join-Path $dest $key
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $path))
    [IO.File]::WriteAllBytes($path, $files[$key])
    if (![Linq.Enumerable]::SequenceEqual([byte[]]$files[$key], [IO.File]::ReadAllBytes($path))) {
        throw "Read-back mismatch: $key"
    }
}
