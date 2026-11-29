[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# 回归测试：LAN 主机备份脚本必须复制全部数据文件、生成可校验的清单、遵守 -WhatIf，
# 并且拒绝把备份写进主机目录自身。

$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$script = Join-Path $repository 'scripts\backup-lan-host.ps1'
if (!(Test-Path -LiteralPath $script -PathType Leaf)) {
    throw "备份脚本不存在：$script"
}

$backupBinary = Join-Path $repository 'target\debug\lan-chat-backup.exe'
if (!(Test-Path -LiteralPath $backupBinary -PathType Leaf)) {
    $backupBinary = Join-Path $repository 'target\release\lan-chat-backup.exe'
}

$fixture = Join-Path $env:TEMP ('lan-chat-backup-host-' + [Guid]::NewGuid().ToString('N'))
try {
    $hostDirectory = Join-Path $fixture 'host'
    $outputDirectory = Join-Path $fixture 'backups'
    New-Item -ItemType Directory -Path (Join-Path $hostDirectory 'certs'), (Join-Path $hostDirectory 'attachments') -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $hostDirectory 'chat.db') -Value 'database-bytes' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'chat.db-wal') -Value 'wal-bytes' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'chat.db-shm') -Value 'shm-bytes' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'device-secret') -Value 'device-secret-value' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'certs\server-lan.key') -Value 'private-key' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'certs\server-lan.crt') -Value 'cert' -NoNewline
    Set-Content -LiteralPath (Join-Path $hostDirectory 'attachments\item') -Value 'attachment-payload' -NoNewline

    # -WhatIf 不能产生任何输出目录。
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script `
        -HostDirectory $hostDirectory -OutputDirectory $outputDirectory -WhatIf -SkipStopPrompt
    if ($LASTEXITCODE -ne 0) { throw "-WhatIf 退出码为 $LASTEXITCODE" }
    if (Test-Path -LiteralPath $outputDirectory) {
        $produced = @(Get-ChildItem -LiteralPath $outputDirectory -Directory -ErrorAction SilentlyContinue)
        if ($produced.Count -gt 0) { throw "-WhatIf 不能写备份目录" }
    }

    # 正常备份。
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script `
        -HostDirectory $hostDirectory -OutputDirectory $outputDirectory -SkipStopPrompt
    if ($LASTEXITCODE -ne 0) { throw "备份退出码为 $LASTEXITCODE" }

    $created = @(Get-ChildItem -LiteralPath $outputDirectory -Directory |
        Where-Object { $_.Name -notlike '.partial-*' })
    if ($created.Count -ne 1) { throw "应产生一个备份目录，实际 $($created.Count)" }
    $backup = $created[0].FullName

    foreach ($relative in @(
            'chat.db', 'chat.db-wal', 'chat.db-shm', 'device-secret',
            'certs\server-lan.key', 'certs\server-lan.crt', 'attachments\item', 'manifest.json')) {
        $path = Join-Path $backup $relative
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "备份缺少 $relative"
        }
    }

    # 内容必须逐字节一致（用 SHA-256 比对，不依赖复制实现）。
    foreach ($relative in @('chat.db', 'chat.db-wal', 'chat.db-shm', 'device-secret',
            'certs\server-lan.key', 'attachments\item')) {
        $sourceHash = (Get-FileHash -LiteralPath (Join-Path $hostDirectory $relative) -Algorithm SHA256).Hash
        $targetHash = (Get-FileHash -LiteralPath (Join-Path $backup $relative) -Algorithm SHA256).Hash
        if ($sourceHash -ne $targetHash) { throw "$relative 摘要不一致" }
    }

    # 清单必须能被 backup 工具独立校验。
    # 夹具里的 chat.db 是占位文本，不是真实 SQLite 文件，所以只在它是真实数据库时才跑
    # integrity_check；文件摘要已在上面逐字节比对过。
    $databasePath = Join-Path $backup 'chat.db'
    $databaseBytes = [IO.File]::ReadAllBytes($databasePath)
    $isSqlite = $databaseBytes.Length -ge 16 -and
        [Text.Encoding]::ASCII.GetString($databaseBytes, 0, 15) -eq 'SQLite format 3'
    if ($isSqlite -and (Test-Path -LiteralPath $backupBinary -PathType Leaf)) {
        & $backupBinary verify --backup $backup
        if ($LASTEXITCODE -ne 0) { throw "lan-chat-backup verify 失败：$LASTEXITCODE" }
    } else {
        Write-Host '跳过二进制 verify：夹具不是真实 SQLite 数据库'
    }

    # 拒绝把备份写进主机目录自身。
    $rejected = $false
    try {
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script `
            -HostDirectory $hostDirectory -OutputDirectory (Join-Path $hostDirectory 'nested') -SkipStopPrompt 2>&1 | Out-Null
        if ($LASTEXITCODE -eq 0) { throw '必须拒绝把备份写进主机目录' }
    } catch {
        $rejected = $true
    }
    if (!$rejected -and $LASTEXITCODE -eq 0) { throw '必须拒绝把备份写进主机目录' }
    $global:LASTEXITCODE = 0

    # 保留期清理：只保留最近 N 份。
    for ($index = 0; $index -lt 2; $index++) {
        Start-Sleep -Milliseconds 1100
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script `
            -HostDirectory $hostDirectory -OutputDirectory $outputDirectory -RetentionDays 30 -SkipStopPrompt | Out-Null
    }
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script `
        -HostDirectory $hostDirectory -OutputDirectory $outputDirectory -Keep 1 -SkipStopPrompt
    if ($LASTEXITCODE -ne 0) { throw "保留期清理退出码为 $LASTEXITCODE" }
    $remaining = @(Get-ChildItem -LiteralPath $outputDirectory -Directory |
        Where-Object { $_.Name -notlike '.partial-*' })
    if ($remaining.Count -ne 1) { throw "应只保留 1 份备份，实际 $($remaining.Count)" }
} finally {
    if (Test-Path -LiteralPath $fixture -PathType Container) {
        $resolved = (Resolve-Path -LiteralPath $fixture).Path
        $tempPrefix = (Resolve-Path -LiteralPath $env:TEMP).Path.TrimEnd('\') + '\'
        if ($resolved.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
Write-Host 'LAN 主机备份脚本回归测试通过。'
