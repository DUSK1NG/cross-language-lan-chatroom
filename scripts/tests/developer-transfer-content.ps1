[CmdletBinding()]
param()

# 回归测试：内容扫描器必须命中合成凭据，放行 allowlist 占位示例，
# 并且**只输出规则名/文件/行号**——绝不回显匹配内容。

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$scanner = Join-Path $repository 'scripts\scan-developer-transfer.ps1'
if (!(Test-Path -LiteralPath $scanner -PathType Leaf)) {
    throw "扫描器不存在：$scanner"
}

$fixture = Join-Path $env:TEMP ('lan-chat-transfer-scan-' + [Guid]::NewGuid().ToString('N'))
try {
    $package = Join-Path $fixture 'package'
    New-Item -ItemType Directory -Path $package -Force | Out-Null

    # 1. 普通 Markdown 里的合成私钥。
    $privateKeyMarker = '-----BEGIN OPENSSH PRIVATE KEY-----'
    Set-Content -LiteralPath (Join-Path $package 'notes.md') -Value @(
        '# notes',
        $privateKeyMarker,
        'b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW',
        '-----END OPENSSH PRIVATE KEY-----'
    ) -Encoding utf8

    # 2. patch 里的 GitHub token。
    $githubToken = 'ghp_' + ('A' * 36)
    Set-Content -LiteralPath (Join-Path $package 'working.patch') -Value @(
        'diff --git a/.env b/.env',
        "+GITHUB_TOKEN=$githubToken"
    ) -Encoding utf8

    # 3. 云 access key。
    $awsKey = 'AKIA' + ('B' * 16)
    Set-Content -LiteralPath (Join-Path $package 'deploy.md') -Value "aws_access_key_id = $awsKey" -Encoding utf8

    # 4. JWT。
    $jwt = 'eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U'
    Set-Content -LiteralPath (Join-Path $package 'session.txt') -Value "Authorization: Bearer $jwt" -Encoding utf8

    # 5. 占位示例：必须放行。
    Set-Content -LiteralPath (Join-Path $package 'operations.md') -Value @(
        'ssh -i <credential-path> <user>@<host>',
        'health endpoint: http://127.0.0.1:8889/healthz',
        'example host: 192.168.1.10'
    ) -Encoding utf8

    # 6. 二进制文件：跳过内容扫描但报告。
    [System.IO.File]::WriteAllBytes((Join-Path $package 'blob.bin'), [byte[]](0, 1, 2, 3, 0, 5))

    # 7. 文件名规则：数据库文件。
    Set-Content -LiteralPath (Join-Path $package 'chat.db') -Value 'not-a-real-database' -Encoding utf8

    # --- 扫描包目录 ---
    $output = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $scanner `
        -RepositoryRoot $repository -PackageDirectory $package 2>&1
    $exit = $LASTEXITCODE
    $text = $output -join "`n"

    if ($exit -eq 0) { throw "含有真实凭据的包必须扫描失败`n$text" }

    # 每条规则都必须命中。
    foreach ($rule in @('pem-private-key', 'github-token', 'aws-access-key', 'jwt', 'database-file')) {
        if ($text -notmatch [regex]::Escape($rule)) {
            throw "未命中规则 $rule`n$text"
        }
    }

    # 绝不能回显匹配到的内容。
    foreach ($secret in @($githubToken, $awsKey, $jwt, $privateKeyMarker, 'b3BlbnNzaC1rZXkt')) {
        if ($text.Contains($secret)) {
            throw "扫描器回显了敏感内容（$($secret.Substring(0, [Math]::Min(12, $secret.Length)))...）"
        }
    }

    # 占位示例必须放行：不能出现 operations.md 的命中。
    if ($text -match 'operations\.md') {
        throw "占位示例被误报`n$text"
    }

    # 二进制必须被跳过并说明。
    if ($text -notmatch 'blob\.bin') {
        throw "二进制文件应被跳过并报告`n$text"
    }

    # --- allowlist：登记后应放行 ---
    $allowlist = Join-Path $fixture 'allowlist.json'
    @{
        rules = @(
            @{ rule = 'github-token'; path = 'working.patch'; reason = '测试占位' },
            @{ rule = 'aws-access-key'; path = 'deploy.md'; reason = '测试占位' },
            @{ rule = 'jwt'; path = 'session.txt'; reason = '测试占位' },
            @{ rule = 'pem-private-key'; path = 'notes.md'; reason = '测试占位' },
            @{ rule = 'database-file'; path = 'chat.db'; reason = '测试占位' }
        )
    } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $allowlist -Encoding utf8

    $output = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $scanner `
        -RepositoryRoot $repository -PackageDirectory $package -AllowlistPath $allowlist 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "allowlist 登记后应扫描通过`n$($output -join "`n")"
    }

    # --- ZIP 条目扫描 ---
    $archive = Join-Path $fixture 'package.zip'
    Compress-Archive -Path (Join-Path $package '*') -DestinationPath $archive -Force
    $output = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $scanner `
        -RepositoryRoot $repository -PackageDirectory $package -ArchivePath $archive 2>&1
    if ($LASTEXITCODE -eq 0) { throw 'ZIP 里的凭据必须被发现' }

    Write-Host '开发者转移内容扫描回归测试通过。'
} finally {
    if (Test-Path -LiteralPath $fixture -PathType Container) {
        $resolved = (Resolve-Path -LiteralPath $fixture).Path
        $tempPrefix = (Resolve-Path -LiteralPath $env:TEMP).Path.TrimEnd('\') + '\'
        if ($resolved.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
