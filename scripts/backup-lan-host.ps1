<#
.SYNOPSIS
备份 LAN Chat 房主（LAN 模式服务端）的整目录数据。

.DESCRIPTION
把主机数据目录里的可恢复内容复制成一个带时间戳的备份目录，并生成 SHA-256 清单。

备份包含私钥与设备绑定密钥，必须加密存放并限制 ACL。脚本默认先提示确认房主已停止：
数据库在运行中被复制可能拿到不一致的快照（WAL 里的提交会丢）。

.PARAMETER HostDirectory
主机数据目录。默认 %LocalAppData%\DUSK1NG\LAN Chat\host。

.PARAMETER OutputDirectory
备份根目录。每次备份在它下面创建一个带时间戳的子目录。不能位于主机数据目录内。

.PARAMETER RetentionDays
保留天数。早于该天数的备份会被删除；至少保留最新一份。

.PARAMETER Keep
只保留最近 N 份备份。与 -RetentionDays 同时给出时按更严格的规则删除。

.PARAMETER BotKeyFile
可选的 bot-key 文件，复制为备份里的 bot-key.json。

.PARAMETER BackupTool
可选的 lan-chat-backup 可执行文件路径。给出时会额外做一次独立校验。

.PARAMETER SkipStopPrompt
跳过「请先停止房主」的确认提示，用于无人值守的计划任务。

.PARAMETER WhatIf
只显示将要执行的复制，不写任何文件。
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$HostDirectory = (Join-Path $env:LOCALAPPDATA 'DUSK1NG\LAN Chat\host'),
    [Parameter(Mandatory)]
    [string]$OutputDirectory,
    [ValidateRange(1, 3650)]
    [int]$RetentionDays = 30,
    [int]$Keep = 0,
    [string]$BotKeyFile = '',
    [string]$BackupTool = '',
    [switch]$SkipStopPrompt
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# 必须备份的文件与目录（相对主机数据目录）。
$RequiredFiles = @('chat.db', 'device-secret')
$OptionalFiles = @('chat.db-wal', 'chat.db-shm', 'bot-key.json')
# 目录全部按「存在就备份」处理：`attachments/` 属 LAN 模式，`chat.db.files/` 属在线模式，
# `archive/` 是 1.4.1 起的历史归档。漏掉后两者会让恢复后的附件与归档历史消失。
$Directories = @('attachments', 'certs', 'chat.db.files', 'archive')

function Resolve-FullPath {
    param([string]$Path, [string]$Label)
    if ([string]::IsNullOrWhiteSpace($Path)) {
        throw "$Label 不能为空"
    }
    return [IO.Path]::GetFullPath($Path)
}

function Test-UnderPath {
    param([string]$Child, [string]$Parent)
    $normalizedParent = $Parent.TrimEnd('\', '/')
    $prefix = $normalizedParent + [IO.Path]::DirectorySeparatorChar
    return $Child.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
}

$hostRoot = Resolve-FullPath $HostDirectory 'HostDirectory'
$outputRoot = Resolve-FullPath $OutputDirectory 'OutputDirectory'

if (!(Test-Path -LiteralPath $hostRoot -PathType Container)) {
    throw "主机数据目录不存在：$hostRoot"
}
# 备份写进主机目录会污染数据，并且下一次备份会把上一次的备份也复制进去。
if ($outputRoot -eq $hostRoot -or (Test-UnderPath $outputRoot $hostRoot)) {
    throw "备份目录不能位于主机数据目录内：$outputRoot"
}
if (Test-UnderPath $hostRoot $outputRoot) {
    throw "主机数据目录不能位于备份目录内：$hostRoot"
}

foreach ($name in $RequiredFiles) {
    $path = Join-Path $hostRoot $name
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "主机数据目录缺少 $name：$path"
    }
}
# 至少要有 attachments/ 或 chat.db.files/ 之一，否则说明 HostDirectory 指错了。
if (!(Test-Path -LiteralPath (Join-Path $hostRoot 'attachments') -PathType Container) -and
    !(Test-Path -LiteralPath (Join-Path $hostRoot 'chat.db.files') -PathType Container)) {
    throw "主机数据目录既没有 attachments/ 也没有 chat.db.files/：$hostRoot"
}
if (![string]::IsNullOrWhiteSpace($BotKeyFile)) {
    $resolvedBotKey = Resolve-FullPath $BotKeyFile 'BotKeyFile'
    if (!(Test-Path -LiteralPath $resolvedBotKey -PathType Leaf)) {
        throw "bot-key 文件不存在：$resolvedBotKey"
    }
}

if (!$SkipStopPrompt -and !$WhatIfPreference) {
    Write-Host '请先停止 LAN Chat 房主（关闭服务端）。运行中的数据库复制可能得到不一致的快照。' -ForegroundColor Yellow
    $answer = Read-Host '已停止？输入 YES 继续'
    if ($answer -ne 'YES') {
        throw '已取消：未确认房主已停止'
    }
}

$timestamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH-mm-ssZ')
$backupRoot = Join-Path $outputRoot $timestamp
if (Test-Path -LiteralPath $backupRoot) {
    throw "备份目录已存在，拒绝覆盖：$backupRoot"
}

# 先写 .partial-*，全部校验通过后再原子发布，避免半成品看起来像可用备份。
$partialRoot = Join-Path $outputRoot ('.partial-' + [Guid]::NewGuid().ToString('N'))

try {
    if ($PSCmdlet.ShouldProcess($backupRoot, '复制主机数据目录')) {
        New-Item -ItemType Directory -Path $partialRoot -Force | Out-Null

        foreach ($name in $RequiredFiles) {
            Copy-Item -LiteralPath (Join-Path $hostRoot $name) -Destination (Join-Path $partialRoot $name) -Force
        }
        foreach ($name in $OptionalFiles) {
            $source = Join-Path $hostRoot $name
            if (Test-Path -LiteralPath $source -PathType Leaf) {
                Copy-Item -LiteralPath $source -Destination (Join-Path $partialRoot $name) -Force
            }
        }
        foreach ($name in $Directories) {
            $source = Join-Path $hostRoot $name
            if (Test-Path -LiteralPath $source -PathType Container) {
                Copy-Item -LiteralPath $source -Destination (Join-Path $partialRoot $name) -Recurse -Force
            }
        }
        if (![string]::IsNullOrWhiteSpace($BotKeyFile)) {
            Copy-Item -LiteralPath $resolvedBotKey -Destination (Join-Path $partialRoot 'bot-key.json') -Force
        }

        # 生成清单：与 lan-chat-backup 的格式一致，便于独立校验。
        $entries = New-Object System.Collections.Generic.List[object]
        Get-ChildItem -LiteralPath $partialRoot -Recurse -File | Sort-Object FullName | ForEach-Object {
            $relative = $_.FullName.Substring($partialRoot.Length).TrimStart('\', '/').Replace('\', '/')
            $entries.Add([ordered]@{
                    path   = $relative
                    size   = $_.Length
                    sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
                })
        }
        if ($entries.Count -eq 0) {
            throw '备份目录为空，未复制任何文件'
        }
        $manifest = [ordered]@{
            version    = 1
            created_at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
            database   = 'chat.db'
            files      = $entries
        }
        # 必须无 BOM：Rust 的 serde_json 不接受 BOM，否则 verify 解析失败。
        $manifestJson = $manifest | ConvertTo-Json -Depth 6
        [IO.File]::WriteAllText(
            (Join-Path $partialRoot 'manifest.json'),
            $manifestJson,
            (New-Object System.Text.UTF8Encoding($false)))

        # 备份自身再校验一次：清单摘要必须与文件一致。
        foreach ($entry in $entries) {
            $path = Join-Path $partialRoot $entry.path.Replace('/', '\')
            $actual = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $entry.sha256) {
                throw "备份自检失败：$($entry.path) 摘要不一致"
            }
        }

        if (![string]::IsNullOrWhiteSpace($BackupTool)) {
            $tool = Resolve-FullPath $BackupTool 'BackupTool'
            if (!(Test-Path -LiteralPath $tool -PathType Leaf)) {
                throw "备份工具不存在：$tool"
            }
            # 工具要求目录名就是清单目录；先用临时目录名校验，再发布。
            & $tool verify --backup $partialRoot
            if ($LASTEXITCODE -ne 0) {
                throw "lan-chat-backup verify 失败：$LASTEXITCODE"
            }
        }

        Move-Item -LiteralPath $partialRoot -Destination $backupRoot
        $totalBytes = 0L
        foreach ($entry in $entries) { $totalBytes += [int64]$entry['size'] }
        Write-Host "备份完成：$backupRoot" -ForegroundColor Green
        Write-Host "文件 $($entries.Count) 个，共 $totalBytes 字节"
    }

    if (!$WhatIfPreference -and (Test-Path -LiteralPath $backupRoot -PathType Container)) {
        # 保留期清理：只删「目录名符合时间戳、且清单存在且自检通过」的备份。
        # 只看名字形状会删掉用户手工放进来的同名目录。
        $allBackups = @(Get-ChildItem -LiteralPath $outputRoot -Directory |
            Where-Object { $_.Name -match '^\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}Z$' } |
            Sort-Object Name)
        $verified = New-Object System.Collections.Generic.List[object]
        foreach ($entry in $allBackups) {
            $manifestPath = Join-Path $entry.FullName 'manifest.json'
            if (!(Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
                Write-Host "跳过没有清单的目录（请人工确认）：$($entry.Name)" -ForegroundColor DarkYellow
                continue
            }
            try {
                $parsed = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
                $ok = $true
                foreach ($fileEntry in $parsed.files) {
                    $path = Join-Path $entry.FullName ([string]$fileEntry.path).Replace('/', '\')
                    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { $ok = $false; break }
                    $actual = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
                    if ($actual -ne [string]$fileEntry.sha256) { $ok = $false; break }
                }
                if (!$ok) {
                    Write-Host "跳过校验失败的目录（请人工确认）：$($entry.Name)" -ForegroundColor DarkYellow
                    continue
                }
            } catch {
                Write-Host "跳过无法解析清单的目录（请人工确认）：$($entry.Name)" -ForegroundColor DarkYellow
                continue
            }
            $verified.Add($entry)
        }

        $cutoff = (Get-Date).ToUniversalTime().AddDays(-$RetentionDays)
        $removable = New-Object System.Collections.Generic.List[object]
        foreach ($entry in $verified) {
            $parsedTime = [datetime]::MinValue
            $parsedOk = [datetime]::TryParseExact(
                $entry.Name, 'yyyy-MM-ddTHH-mm-ssZ',
                [Globalization.CultureInfo]::InvariantCulture,
                [Globalization.DateTimeStyles]::AssumeUniversal, [ref]$parsedTime)
            if ($parsedOk -and $parsedTime -lt $cutoff) { $removable.Add($entry) }
        }
        # 最新一份永不删除：按时间序保留最后一份。
        $survivors = $verified.Count - $removable.Count
        foreach ($entry in $removable) {
            if ($survivors -le 1) { break }
            if ($PSCmdlet.ShouldProcess($entry.FullName, '删除过期备份')) {
                Remove-Item -LiteralPath $entry.FullName -Recurse -Force
                Write-Host "已删除过期备份：$($entry.Name)"
            }
            $survivors--
        }

        if ($Keep -gt 0) {
            $remaining = New-Object System.Collections.Generic.List[object]
            foreach ($entry in $verified) {
                if (Test-Path -LiteralPath $entry.FullName -PathType Container) { $remaining.Add($entry) }
            }
            if ($remaining.Count -gt $Keep) {
                foreach ($entry in $remaining[0..($remaining.Count - $Keep - 1)]) {
                    if ($PSCmdlet.ShouldProcess($entry.FullName, '按保留份数删除')) {
                        Remove-Item -LiteralPath $entry.FullName -Recurse -Force
                        Write-Host "已删除旧备份：$($entry.Name)"
                    }
                }
            }
        }
    }
} finally {
    # 失败或 -WhatIf 时清掉临时目录，备份根目录不留下半成品。
    if (Test-Path -LiteralPath $partialRoot -PathType Container) {
        Remove-Item -LiteralPath $partialRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
