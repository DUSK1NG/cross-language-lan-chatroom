[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$RepositoryRoot,
    [Parameter(Mandatory)]
    [string]$PackageDirectory,
    [string]$ArchivePath = '',
    [string]$AllowlistPath = ''
)

# 扫描开发者转移包的内容，拒绝真实凭据。
#
# 只检查文件名（现有脚本已做）不够：`working.patch`、`git-history.bundle` 里的 blob、
# ZIP 条目都可能夹带私钥或 token。本脚本按内容匹配。
#
# 输出只包含「规则名、文件、行号」——**绝不打印匹配到的内容**，否则扫描器本身
# 就成了泄露渠道（终端回滚、CI 日志、截图）。

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Root = [System.IO.Path]::GetFullPath((Split-Path -Parent (Split-Path -Parent $PSScriptRoot)))
if ([string]::IsNullOrWhiteSpace($AllowlistPath)) {
    $AllowlistPath = Join-Path $Root 'deploy\developer-transfer-allowlist.json'
}

# 单文件大小上限：超过就跳过内容扫描并告警（二进制大文件）。
$MaxScanBytes = 32MB
# 二进制判定的采样长度。
$BinaryProbeBytes = 8192

# 规则：名称 + 正则 + 说明。正则只用于「是否存在」，从不回显。
$Rules = @(
    @{ Name = 'pem-private-key';        Pattern = '-----BEGIN (RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----' }
    @{ Name = 'openssh-private-key';    Pattern = 'ssh-(rsa|ed25519|dss)\s+AAAA[A-Za-z0-9+/=]{100,}' }
    @{ Name = 'aws-access-key';         Pattern = '\b(AKIA|ASIA)[0-9A-Z]{16}\b' }
    @{ Name = 'aws-secret-key';         Pattern = '(?i)aws_?secret_?access_?key\s*[=:]\s*["'']?[A-Za-z0-9/+=]{40}' }
    @{ Name = 'github-token';           Pattern = '\bgh[pousr]_[A-Za-z0-9]{36,}\b' }
    @{ Name = 'github-pat';             Pattern = '\bgithub_pat_[A-Za-z0-9_]{60,}\b' }
    @{ Name = 'slack-token';            Pattern = '\bxox[abposr]-[A-Za-z0-9-]{10,}\b' }
    @{ Name = 'openai-key';             Pattern = '\bsk-[A-Za-z0-9]{32,}\b' }
    @{ Name = 'anthropic-key';          Pattern = '\bsk-ant-[A-Za-z0-9_-]{20,}\b' }
    @{ Name = 'jwt';                    Pattern = '\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b' }
    @{ Name = 'ssh-private-key-path';   Pattern = '(?i)(~|\$HOME|/home/[a-z0-9_-]+|C:\\Users\\[^\\\s]+)\\/?\.ssh\\?/[A-Za-z0-9_.-]*(id_rsa|id_ed25519|_ed25519|_rsa)' }
    @{ Name = 'database-file';          Pattern = '(?i)^[^:]*\.(db|sqlite3?|db-wal|db-shm)$' }
    @{ Name = 'bot-key-json';           Pattern = '(?i)"(bot_key|botKey|openapi_key|openApiKey)"\s*:\s*"[A-Za-z0-9+/=_-]{16,}"' }
    @{ Name = 'firebase-credential';    Pattern = '(?i)"(private_key|client_email)"\s*:\s*"[^"]*@[^"]*\.iam\.gserviceaccount\.com"' }
    @{ Name = 'private-ipv4';           Pattern = '\b(10\.\d{1,3}|172\.(1[6-9]|2\d|3[01])\.\d{1,3}|192\.168)\.\d{1,3}\b' }
)

# allowlist：`{ "rules": [ { "rule": "...", "path": "...", "reason": "..." } ] }`
# 只允许「规则 + 精确路径」这一种组合，永不按内容白名单放行。
$Allowed = @()
if (Test-Path -LiteralPath $AllowlistPath -PathType Leaf) {
    $parsed = Get-Content -LiteralPath $AllowlistPath -Raw | ConvertFrom-Json
    if ($null -ne $parsed -and $null -ne $parsed.rules) {
        $Allowed = @($parsed.rules)
    }
}

function Test-Allowed([string]$RuleName, [string]$RelativePath) {
    foreach ($entry in $Allowed) {
        $entryPath = [string]$entry.path
        if ([string]$entry.rule -eq $RuleName -and $entryPath -eq $RelativePath) {
            return $true
        }
    }
    return $false
}

function Test-BinaryContent([byte[]]$Bytes) {
    $probe = [Math]::Min($Bytes.Length, $BinaryProbeBytes)
    for ($index = 0; $index -lt $probe; $index++) {
        if ($Bytes[$index] -eq 0) { return $true }
    }
    return $false
}

# 命中集合：rule|path|line。用哈希表去重。
$Hits = [System.Collections.Generic.HashSet[string]]::new()
$Skipped = [System.Collections.Generic.List[string]]::new()

function Add-Hit([string]$RuleName, [string]$RelativePath, [int]$Line) {
    if (Test-Allowed $RuleName $RelativePath) { return }
    [void]$Hits.Add("$RuleName|$RelativePath|$Line")
}

function Scan-Content([string]$RelativePath, [byte[]]$Bytes) {
    if ($null -eq $Bytes -or $Bytes.Length -eq 0) { return }
    if ($Bytes.Length -gt $MaxScanBytes) {
        $Skipped.Add("$RelativePath (超过 $([int]($MaxScanBytes / 1MB)) MiB)")
        return
    }
    # 文件名规则与内容无关，单独判断。
    foreach ($rule in $Rules) {
        if ($rule.Name -eq 'database-file') {
            if ($RelativePath -match $rule.Pattern) { Add-Hit $rule.Name $RelativePath 0 }
        }
    }
    if (Test-BinaryContent $Bytes) {
        $Skipped.Add("$RelativePath (二进制)")
        return
    }
    $text = [System.Text.Encoding]::UTF8.GetString($Bytes)
    $lines = $text -split "`r?`n"
    for ($index = 0; $index -lt $lines.Length; $index++) {
        $line = $lines[$index]
        # 跳过明显是占位示例的行（<host>、example.com、RFC 1918 文档地址等）。
        if ($line -match '<[A-Za-z_-]+>' -or
            $line -match '(?i)\b(example\.(com|org|net)|placeholder|redacted|changeme|your[-_]?host)\b' -or
            $line -match '\b(192\.168\.1\.10|10\.0\.0\.1|172\.16\.0\.1)\b') {
            continue
        }
        foreach ($rule in $Rules) {
            if ($rule.Name -eq 'database-file') { continue }
            if ($line -match $rule.Pattern) {
                Add-Hit $rule.Name $RelativePath ($index + 1)
            }
        }
    }
}

function Scan-File([string]$FullPath, [string]$RelativePath) {
    if (!(Test-Path -LiteralPath $FullPath -PathType Leaf)) { return }
    $bytes = [System.IO.File]::ReadAllBytes($FullPath)
    Scan-Content $RelativePath $bytes
}

# --- 1. 普通文件（整个转移包目录） ---
if (!(Test-Path -LiteralPath $PackageDirectory -PathType Container)) {
    throw "转移包目录不存在：$PackageDirectory"
}
$packageRoot = [System.IO.Path]::GetFullPath($PackageDirectory)
Write-Host "扫描转移包目录：$packageRoot"
foreach ($file in Get-ChildItem -LiteralPath $packageRoot -Recurse -File -Force) {
    $relative = $file.FullName.Substring($packageRoot.Length).TrimStart('\', '/').Replace('\', '/')
    # 跳过 Git bundle：它由下面的专门逻辑处理（二进制，需要解包）。
    if ($relative -like '*git-history.bundle') { continue }
    Scan-File $file.FullName $relative
}

# --- 2. Git bundle：列出 refs，在临时仓库读取全部 blob ---
$bundle = Get-ChildItem -LiteralPath $packageRoot -Recurse -File -Force -Filter 'git-history.bundle' |
    Select-Object -First 1
if ($null -ne $bundle) {
    Write-Host "扫描 Git bundle：$($bundle.Name)"
    $git = Get-Command git.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($null -eq $git) { throw '扫描 Git bundle 需要 git.exe。' }
    $scratch = Join-Path ([System.IO.Path]::GetTempPath()) ('lan-chat-bundle-scan-' + [Guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Path $scratch -Force | Out-Null
        & $git.Source -C $scratch init --quiet 2>&1 | Out-Null
        if ($LASTEXITCODE -ne 0) { throw '无法创建临时仓库来扫描 bundle。' }
        & $git.Source -C $scratch fetch --quiet $bundle.FullName '+refs/*:refs/scan/*' 2>&1 | Out-Null
        if ($LASTEXITCODE -ne 0) { throw '无法从 bundle 读取 refs。' }

        # 先按「文件名」检查所有历史路径。
        $historyPaths = @(& $git.Source -C $scratch log --all --pretty=format: --name-only 2>&1)
        foreach ($historyPath in $historyPaths) {
            if ([string]::IsNullOrWhiteSpace($historyPath)) { continue }
            foreach ($rule in $Rules) {
                if ($rule.Name -eq 'database-file' -and $historyPath -match $rule.Pattern) {
                    Add-Hit $rule.Name ("git-history.bundle:$historyPath") 0
                }
            }
        }

        # 再按「内容」扫描每个 blob。用 cat-file --batch 一次性读，避免逐 blob 起进程。
        $blobs = @(& $git.Source -C $scratch rev-list --objects --all 2>&1 |
                ForEach-Object {
                    $parts = $_ -split ' ', 2
                    if ($parts.Count -eq 2) { [PSCustomObject]@{ Sha = $parts[0]; Path = $parts[1] } }
                } |
                Where-Object { $_.Sha -match '^[0-9a-f]{40,64}$' })
        $blobCount = 0
        foreach ($blob in $blobs) {
            $type = (& $git.Source -C $scratch cat-file -t $blob.Sha 2>&1)
            if ($type -ne 'blob') { continue }
            $blobBytes = & $git.Source -C $scratch cat-file blob $blob.Sha 2>&1
            # PowerShell 会把二进制当字符串；转回字节再判定。
            $bytes = [System.Text.Encoding]::UTF8.GetBytes(($blobBytes -join "`n"))
            Scan-Content ("git-history.bundle:$($blob.Path)") $bytes
            $blobCount++
        }
        Write-Host "已扫描 $blobCount 个历史 blob"
    } finally {
        if (Test-Path -LiteralPath $scratch -PathType Container) {
            Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
} else {
    Write-Host '未找到 git-history.bundle，跳过历史扫描'
}

# --- 3. ZIP 归档：逐个文本条目扫描 ---
if (![string]::IsNullOrWhiteSpace($ArchivePath)) {
    if (!(Test-Path -LiteralPath $ArchivePath -PathType Leaf)) {
        throw "归档文件不存在：$ArchivePath"
    }
    Write-Host "扫描归档：$ArchivePath"
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $ArchivePath).Path)
    try {
        foreach ($entry in $zip.Entries) {
            if ($entry.Length -eq 0) { continue }
            if ($entry.FullName -like '*git-history.bundle') { continue }
            $stream = $entry.Open()
            try {
                $buffer = New-Object System.IO.MemoryStream
                $stream.CopyTo($buffer)
                Scan-Content $entry.FullName $buffer.ToArray()
            } finally {
                $stream.Dispose()
            }
        }
    } finally {
        $zip.Dispose()
    }
}

# --- 4. 结果 ---
foreach ($skipped in $Skipped) {
    Write-Host "跳过内容扫描：$skipped" -ForegroundColor DarkYellow
}

if ($Hits.Count -eq 0) {
    Write-Host '内容扫描通过：未发现真实凭据。' -ForegroundColor Green
    exit 0
}

# 只输出规则名、文件和行号——绝不回显匹配内容。
Write-Host '' 
Write-Host "内容扫描失败：发现 $($Hits.Count) 处可疑内容。" -ForegroundColor Red
foreach ($hit in ($Hits | Sort-Object)) {
    $parts = $hit -split '\|', 3
    if ($parts[2] -eq '0') {
        Write-Host ("  [{0}] {1}" -f $parts[0], $parts[1])
    } else {
        Write-Host ("  [{0}] {1}:{2}" -f $parts[0], $parts[1], $parts[2])
    }
}
Write-Host ''
Write-Host '处理方式：从来源删除该内容，或（仅占位示例）在 deploy/developer-transfer-allowlist.json 里按「规则 + 精确路径」登记。' -ForegroundColor Yellow
Write-Host '不要为了让扫描通过而放宽规则。' -ForegroundColor Yellow
exit 1
