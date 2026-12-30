#requires -Version 7.2
# Offline integration and parser checks. Run with an existing Git checkout containing
# the commit recorded in generated.rs. The build script in this sandbox is a stub.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'winc-values.ps1')
$expected = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../src/winc/generated.rs')).Replace("`r`n","`n")
if ($expected -cnotmatch 'REVISION: &str = "([a-f0-9]{40})"') { throw 'Missing revision' }
$revision = $Matches[1]
$repo = (Resolve-Path -LiteralPath $Path).ProviderPath
$gitArgs = @('--no-lazy-fetch','--no-replace-objects','--no-optional-locks','-C',$repo)
$objects = git @gitArgs rev-parse --path-format=absolute --git-path objects
if ($LASTEXITCODE) { throw 'Cannot open local Winc repository' }
$lib = (git @gitArgs cat-file blob "$($revision):crates/winc-theme/src/lib.rs") -join "`n"
$themes = (git @gitArgs cat-file blob "$($revision):crates/winc-theme/src/winc.rs") -join "`n"
if ($LASTEXITCODE) { throw 'Recorded commit is missing locally' }

function Assert-WincResult([bool]$Ok,[string]$Message) {
    if (!$Ok) { throw "Failed: $Message" }
    Write-Host "PASS $Message"
}
function Assert-WincReject([scriptblock]$Action,[string]$Message) {
    $reason = ''
    try { $null = & $Action } catch { $reason = $_.Exception.Message }
    Assert-WincResult ($reason.Contains($Message)) "reject $Message ($reason)"
}

$actual = ConvertTo-WincConstants $revision $lib $themes
Assert-WincResult ($actual -ceq $expected -and [regex]::Matches($actual,': (?:f32|u32) =').Count -eq 42) 'pinned constants'
$changed = $lib -creplace '(?m)^pub const UI_FONT: f32 = .*$', 'pub const UI_FONT: f32 = 15.25;'
Assert-WincResult ((ConvertTo-WincConstants $revision $changed $themes).Contains('UI_FONT: f32 = 15.25;')) 'numeric update'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib.Replace('UI_FONT: f32','UI_FONT: f64')) $themes } 'UI_FONT'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib.Replace('TOP_BAR:','NEW_BAR:')) $themes } 'TOP_BAR'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib + "`npub const TREE_ROW: f32 = 25.0;") $themes } 'TREE_ROW'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib -creplace 'TAB_GAP: f32 = [^;]+;', 'TAB_GAP: f32 = 900.0;') $themes } '超出允许范围'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib -creplace 'TAB_WIDTH_MIN: f32 = [^;]+;', 'TAB_WIDTH_MIN: f32 = 230.0;' -creplace 'TAB_WIDTH_MAX: f32 = [^;]+;', 'TAB_WIDTH_MAX: f32 = 150.0;') $themes } 'TAB_WIDTH_MIN 不能大于 TAB_WIDTH_MAX'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib -creplace 'RADIUS_TAB: f32 = [^;]+;', 'RADIUS_TAB: f32 = include!("untrusted");') $themes } 'RADIUS_TAB'
Assert-WincReject { ConvertTo-WincConstants $revision ($lib.Replace('frame: Color,','frame: String,')) $themes } 'frame 类型'
Assert-WincReject { ConvertTo-WincConstants $revision $lib ($themes.Replace('frame: hex','new_field: hex')) } '新字段 new_field'
Assert-WincReject { ConvertTo-WincConstants $revision $lib ($themes -creplace '(?m)^    frame: hex.*$', '') } '缺少字段 frame'
Assert-WincReject { ConvertTo-WincConstants $revision $lib ($themes.Replace('frame: hex','frame: rgba')) } '六位 RGB'
Assert-WincReject { ConvertTo-WincConstants $revision $lib ($themes -creplace 'text_muted: hex\(.+?\)', 'text_muted: hex(0xFAFAFA)') } '对比度'
Assert-WincReject { ConvertTo-WincConstants $revision $lib ($themes.Replace('dark: false','dark: true')) } '明暗'

# A disposable bare repo with local refs points to existing objects, with no checkout or writes upstream.
$base = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$leaf = 'qinote-winc-' + [Guid]::NewGuid().ToString('N')
$temp = Join-Path $base $leaf
$null = New-Item -ItemType Directory -Path $temp
try {
    $bare = Join-Path $temp 'winc.git'
    $generated = Join-Path $temp 'src/winc/generated.rs'
    $testTools = Join-Path $temp 'tools'
    $update = Join-Path $testTools 'update-winc.ps1'
    $meta = Join-Path $testTools 'winc/checks.json'
    foreach ($folder in 'winc.git/objects/info','winc.git/refs/tags','winc.git/refs/heads','src/winc','tools/winc') {
        [void][IO.Directory]::CreateDirectory((Join-Path $temp $folder))
    }
    [IO.File]::WriteAllText((Join-Path $bare 'objects/info/alternates'), "$objects`n")
    [IO.File]::WriteAllText((Join-Path $bare 'HEAD'), "ref: refs/heads/dev`n")
    foreach ($ref in 'refs/heads/dev','refs/tags/test-v1') { [IO.File]::WriteAllText((Join-Path $bare $ref), "$revision`n") }
    foreach ($file in 'update-winc.ps1','winc-values.ps1','winc/checks.json') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination (Join-Path $testTools $file)
    }
    [IO.File]::WriteAllText((Join-Path $testTools 'build.ps1'), @'
param($ToolchainRoot,$LlvmMingw,[switch]$Offline)
if (!$Offline) { throw 'Local builds must be offline' }
if ($ToolchainRoot -eq 'fail') { throw 'SIMULATED BUILD ERROR' }
if ($ToolchainRoot -ne 'stub' -or $LlvmMingw -ne 'marker') { throw 'Missing parameters' }
'STUB OK'
'@)
    $initial = 'unmodified fixture'
    [IO.File]::WriteAllText($generated, $initial)
    Assert-WincReject { & $update -Path $bare -Ref dev -Check 6>$null } '未写入'
    Assert-WincReject { & $update -Path $bare -Ref '--help' } '不支持的 Git ref'
    Assert-WincReject { & $update -Path $bare -Build -ToolchainRoot fail 6>$null } 'SIMULATED BUILD ERROR'
    Assert-WincResult ([IO.File]::ReadAllText($generated) -ceq $initial) 'check mode and failed build preserve previous file'
    $run = & $update -Path $bare -Ref test-v1 -Build -ToolchainRoot stub -LlvmMingw marker 6>$null
    Assert-WincResult ($run -ceq 'STUB OK' -and [IO.File]::ReadAllText($generated) -ceq $expected) 'local tag and stub build'
    $before = [IO.File]::GetLastWriteTimeUtc($generated)
    & $update -Path $bare -Ref $revision -Check
    & $update -Path $bare
    Assert-WincResult ($before -eq [IO.File]::GetLastWriteTimeUtc($generated)) 'SHA, HEAD and idempotent update'
    $checks = Get-Content -LiteralPath $meta -Raw | ConvertFrom-Json -AsHashtable
    $checks.watch['crates/winc-app/src/view/status.rs'] = '0'*40
    [IO.File]::WriteAllText($meta, ($checks | ConvertTo-Json))
    & $update -Path $bare -Check -WarningVariable warnings
    Assert-WincResult ("$warnings".Contains('status.rs')) 'shell changes reported'
    [IO.File]::WriteAllText($generated, $initial)
    foreach ($name in $checks.require.Keys) {
        $invalid = $checks.Clone()
        $invalid.require = $checks.require.Clone()
        $invalid.require[$name] = '0'*40
        [IO.File]::WriteAllText($meta, ($invalid | ConvertTo-Json))
        Assert-WincReject { & $update -Path $bare } $name
    }
    Assert-WincResult ([IO.File]::ReadAllText($generated) -ceq $initial) 'contract rejection preserves previous file'
} finally {
    $resolved = (Resolve-Path -LiteralPath $temp).ProviderPath
    if ($resolved -ne (Join-Path $base $leaf)) { throw 'Unexpected temporary path' }
    Remove-Item -LiteralPath $resolved -Recurse
    if (Test-Path -LiteralPath $resolved) { throw "Cleanup failed: $resolved" }
}
