#requires -Version 7.2
<#
.SYNOPSIS
读取 Winc 的 20 个尺寸和 2 组各 11 个 RGB 数值。只更新 src/winc/generated.rs。
.EXAMPLE
pwsh -File tools/update-winc.ps1 -Check
.EXAMPLE
pwsh -File tools/update-winc.ps1 -Ref dev -Build -ToolchainRoot C:\Tools\QiNote
.EXAMPLE
pwsh -File tools/update-winc.ps1 -Path D:\Sources\winc -Check
.DESCRIPTION
默认使用官方 dev，可将 -Ref 换成标签或提交。-Path 只读本地 Git 对象，默认 HEAD，
忽略工作区修改。-Check 发现差异或校验失败时返回非零。-Build 调用本项目构建脚本，配合 -Path 离线构建，
构建异常时还原生成文件。许可、默认主题映射或必要字段变化时，先人工核查再调整适配器。
#>
[CmdletBinding(DefaultParameterSetName='Update')]
param(
    [Parameter(Position=0)][string]$Ref = 'dev',
    [Alias('LocalPath')][ValidateNotNullOrEmpty()][string]$Path,
    [Parameter(ParameterSetName='Check', Mandatory)][switch]$Check,
    [Parameter(ParameterSetName='Build', Mandatory)][switch]$Build,
    [Parameter(ParameterSetName='Build')][string]$ToolchainRoot,
    [Parameter(ParameterSetName='Build')][string]$LlvmMingw
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'winc-values.ps1')
$contract = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'winc/checks.json') -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
$dest = Join-Path (Split-Path -Parent $PSScriptRoot) 'src/winc/generated.rs'
$libPath = 'crates/winc-theme/src/lib.rs'
$themePath = 'crates/winc-theme/src/winc.rs'
$wanted = @($contract.require.Keys) + @($contract.watch.Keys) + @($libPath, $themePath)
$utf8 = [Text.UTF8Encoding]::new($false, $true)

function Invoke-WincGit {
    # Read committed objects only. No checkout, smudge filters, replace refs or submodule operations.
    $start = [Diagnostics.ProcessStartInfo]::new($git)
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.StandardOutputEncoding = $utf8
    $start.RedirectStandardError = $true
    foreach ($key in 'GIT_DIR','GIT_WORK_TREE','GIT_COMMON_DIR','GIT_OBJECT_DIRECTORY','GIT_ALTERNATE_OBJECT_DIRECTORIES') {
        [void]$start.Environment.Remove($key)
    }
    foreach ($arg in (@('--no-lazy-fetch','--no-replace-objects','--no-optional-locks','-C',$repo) + $args)) {
        $start.ArgumentList.Add($arg)
    }
    $proc = [Diagnostics.Process]::Start($start)
    try {
        $err = $proc.StandardError.ReadToEndAsync()
        $result = $proc.StandardOutput.ReadToEnd()
        $proc.WaitForExit()
        if ($proc.ExitCode -or $err.Result -match 'ambiguous') {
            throw "本地 Winc Git 读取失败。请检查 Git 版本、提交及仓库完整性。$($err.Result.Trim())"
        }
        return $result
    } finally { $proc.Dispose() }
}

function Get-WincRemote([string]$Resource, [string]$Accept = 'application/vnd.github+json') {
    $uri = "https://api.github.com/repos/DEEIX-AI/winc/$Resource"
    try {
        Invoke-RestMethod -Uri $uri -Headers @{Accept=$Accept} -UserAgent 'QiNote-theme-update' -MaximumRedirection 0 -TimeoutSec 30
    } catch {
        throw "无法读取 Winc 官方仓库。请检查网络、版本或 GitHub 请求限额，也可用 -Path 离线读取。$($_.Exception.Message)"
    }
}

function Read-WincBlob([string]$File) {
    $item = $blobs[$File]
    if (!$item -or $item.size -gt 524288 -or $item.size -lt 1) { throw "$File 缺失、不是普通文件或超出大小上限。" }
    if ($Path) {
        $bytes = $utf8.GetBytes((Invoke-WincGit cat-file blob $item.sha))
    } else {
        $response = Get-WincRemote "git/blobs/$($item.sha)"
        if ($response.encoding -ne 'base64') { throw "$File 内容编码异常。" }
        $bytes = [Convert]::FromBase64String($response.content)
    }
    # Compare Git blob identity against the exact tree entry, independent of line ending conversion.
    $prefix = $utf8.GetBytes("blob $($bytes.Length)`0")
    $id = [Convert]::ToHexString([Security.Cryptography.SHA1]::HashData([byte[]]($prefix + $bytes)))
    if ($bytes.Length -ne $item.size -or $id -ne $item.sha) { throw "$File 的内容与锁定提交不匹配。" }
    return $utf8.GetString($bytes)
}

function Write-WincAtomic([byte[]]$Content) {
    $tmp = "$dest.$([Guid]::NewGuid().ToString('N')).tmp"
    try {
        [IO.File]::WriteAllBytes($tmp, $Content)
        [IO.File]::Move($tmp, $dest, $true)
    } finally {
        if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) }
    }
}

if (!$Path -and $Ref -match '^(?:[A-Za-z]:[\\/]|\.{1,2}[\\/]|/)') {
    $Path = $Ref
    $Ref = 'HEAD'
}
if ($Path -and !$PSBoundParameters.ContainsKey('Ref')) { $Ref = 'HEAD' }
if ($Ref -cnotmatch '\A[A-Za-z0-9_][A-Za-z0-9_./+-]{0,126}\z' -or $Ref -match '\.\.|//|/\./|[/.]$') {
    throw '不支持的 Git ref。请使用 dev、标签名或提交哈希。'
}
$blobs = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
if ($Path) {
    $git = (Get-Command git -CommandType Application | Select-Object -First 1).Source
    $repo = (Resolve-Path -LiteralPath $Path).ProviderPath
    if (!(Test-Path -LiteralPath (Join-Path $repo '.git')) -and !(Test-Path -LiteralPath (Join-Path $repo 'HEAD') -PathType Leaf)) {
        throw '-Path 需要指向本地 Winc Git 仓库根目录。'
    }
    $revision = (Invoke-WincGit rev-parse --verify --end-of-options "$Ref^{commit}").Trim()
} else {
    $entry = Get-WincRemote "commits/$([Uri]::EscapeDataString($Ref))" 'application/vnd.github.sha'
    $revision = if ($entry -is [string]) { $entry.Trim() } else { $entry.sha }
}
if ($revision -cnotmatch '\A[0-9a-f]{40}\z' -or ($Ref -match '^[0-9a-f]{40}$' -and $revision -ne $Ref)) {
    throw 'Winc 提交解析异常。'
}
Write-Host "Winc $Ref -> $revision"
if ($Path) {
    $tree = Invoke-WincGit ls-tree -r -l $revision -- @wanted
    foreach ($line in $tree.Split("`n")) {
        if ($line -cmatch '^100644 blob ([0-9a-f]{40})\s+(\d+)\t(.+)$') {
            $blobs.Add($Matches[3], @{sha=$Matches[1];size=[long]$Matches[2]})
        }
    }
} else {
    $tree = Get-WincRemote "git/trees/$($revision)?recursive=1"
    if ($tree.truncated) { throw '远程 Git 树不完整，请用 -Path 检查完整本地仓库。' }
    foreach ($item in $tree.tree) {
        if ($item.path -cin $wanted -and $item.mode -eq '100644' -and $item.type -ceq 'blob' -and $item.sha -cmatch '^[0-9a-f]{40}$') {
            $blobs.Add($item.path, $item)
        }
    }
}
foreach ($file in $contract.require.Keys) {
    if (!$blobs.ContainsKey($file) -or $blobs[$file].sha -cne $contract.require[$file]) {
        throw "$file 缺失或已改变。须人工核对许可、署名和默认主题后再调整 tools/winc/checks.json。"
    }
}
foreach ($file in $contract.watch.Keys) {
    if (!$blobs.ContainsKey($file) -or $blobs[$file].sha -cne $contract.watch[$file]) {
        Write-Warning "$file 相对核对基准 $($contract.revision.Substring(0,8)) 已改变。请人工检查布局，本工具只更新数值。"
    }
}
$lib = Read-WincBlob $libPath
$themes = Read-WincBlob $themePath
foreach ($decl in [regex]::Matches($lib, '(?m)^pub const (\w+): f32\b')) {
    $name = $decl.Groups[1].Value
    if (!$wincMetrics.Contains($name) -and $name -cnotin $contract.otherDimensions) { Write-Warning "新增尺寸 $name，未导入。" }
}
foreach ($decl in [regex]::Matches($themes, '(?m)^pub\(super\) const WINC_(\w+)_TOKENS:')) {
    $name = $decl.Groups[1].Value
    if ($name -cnotin $contract.palettes) { Write-Warning "新增主题 $name，未导入。" }
}
$next = ConvertTo-WincConstants $revision $lib $themes
$exists = [IO.File]::Exists($dest)
$old = ''
if ($exists) {
    $original = [IO.File]::ReadAllBytes($dest)
    $old = $utf8.GetString($original).Replace("`r`n", "`n")
}
$changed = $next -cne $old
if ($changed) {
    $lines = $old.Split("`n")
    $scope = ''
    $i = 0
    foreach ($line in $next.Split("`n")) {
        if ($line -cmatch '^pub mod (\w+)') { $scope = "$($Matches[1])." }
        if ($line -cmatch '^\s*pub const (\w+): \S+ = ([^;]+);$' -and ($i -ge $lines.Length -or $lines[$i] -cne $line)) {
            Write-Host "  $scope$($Matches[1]) -> $($Matches[2])"
        }
        $i++
    }
    if ($Check) { throw '发现 Winc 数值或提交差异。未写入，去掉 -Check 可更新。' }
    Write-WincAtomic ($utf8.GetBytes($next))
    Write-Host '已更新 src/winc/generated.rs。'
} else { Write-Host '当前提交和 42 个数值一致。' }

if ($Build) {
    try {
        & (Join-Path $PSScriptRoot 'build.ps1') -ToolchainRoot $ToolchainRoot -LlvmMingw $LlvmMingw -Offline:([bool]$Path)
    } catch {
        if ($changed -and [IO.File]::Exists($dest) -and [IO.File]::ReadAllText($dest) -ceq $next) {
            if ($exists) { Write-WincAtomic $original } else { [IO.File]::Delete($dest) }
            Write-Warning '构建失败，已恢复更新前的 generated.rs。'
        }
        throw
    }
}
