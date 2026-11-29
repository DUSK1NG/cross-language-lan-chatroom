[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$ServiceName = 'LanChatOnline',
    [Parameter(Mandatory)]
    [string]$BinaryPath,
    [Parameter(Mandatory)]
    [string]$DatabasePath,
    [string]$CertificatePath = '',
    [string]$KeyPath = '',
    [string]$HealthListen = '127.0.0.1:8889',
    [string]$Listen = '0.0.0.0:8888',
    [string]$Account = '',
    [string]$Password = '',
    # 服务端是普通控制台程序，没有 `StartServiceCtrlDispatcher` 入口。SCM 无法直接启动它，
    # 必须用 NSSM / WinSW 之类的包装器，或改用「计划任务 + 启动时运行」。
    [string]$ServiceWrapper = '',
    [switch]$Uninstall
)

# 用 sc.exe 把在线服务端注册成 Windows 服务。
#
# 服务账户默认是 LocalSystem；生产应传 -Account 指向一个专用低权限账户，
# 并让数据库与附件目录只对该账户可写。健康端点只允许 loopback。

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Resolve-FullPath {
    param([string]$Path, [string]$Label)
    if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Label 不能为空" }
    return [IO.Path]::GetFullPath($Path)
}

function Test-Loopback {
    param([string]$Value)
    # 服务端只解析数字 SocketAddr（`health::parse_health_listen`），`localhost:` 会在启动时
    # 被拒绝，所以这里也不能放行。
    return $Value -match '^(127\.|\[::1\]:)'
}

if (!$Uninstall) {
    if (!(Test-Loopback $HealthListen)) {
        throw "健康端点只允许 loopback 地址：$HealthListen"
    }
    $binary = Resolve-FullPath $BinaryPath 'BinaryPath'
    if (!(Test-Path -LiteralPath $binary -PathType Leaf)) {
        throw "服务端二进制不存在：$binary"
    }
    $database = Resolve-FullPath $DatabasePath 'DatabasePath'
    $dataDirectory = Split-Path -Parent $database
    if (!(Test-Path -LiteralPath $dataDirectory -PathType Container)) {
        throw "数据库目录不存在：$dataDirectory"
    }
    if (![string]::IsNullOrWhiteSpace($CertificatePath) -and
        !(Test-Path -LiteralPath (Resolve-FullPath $CertificatePath 'CertificatePath') -PathType Leaf)) {
        throw "证书不存在：$CertificatePath"
    }
    if (![string]::IsNullOrWhiteSpace($KeyPath)) {
        $keyPath = Resolve-FullPath $KeyPath 'KeyPath'
        if (!(Test-Path -LiteralPath $keyPath -PathType Leaf)) {
            throw "私钥不存在：$keyPath"
        }
        # 私钥必须只对服务账户可读。
        $acl = Get-Acl -LiteralPath $keyPath
        $explicit = @($acl.Access | Where-Object { !$_.IsInherited })
        $tooOpen = @($explicit | Where-Object {
                $_.FileSystemRights -band [Security.AccessControl.FileSystemRights]::Users
            })
        if ($tooOpen.Count -gt 0) {
            Write-Warning "私钥 $keyPath 对 Users 组可读；请收紧 ACL 后再启动服务"
        }
    }
}

# 服务名必须是字母数字、点和横线。
if ($ServiceName -match '[^\w\.\-]') {
    throw "服务名只能包含字母、数字、点和横线：$ServiceName"
}
$arguments = @()
$binaryArgument = '"' + (Resolve-FullPath $BinaryPath 'BinaryPath').Replace('"', '""') + '"'
if (!$Uninstall) {
    $arguments = @(
        '--mode', 'online',
        '--listen', $Listen,
        '--db', ('"' + $database.Replace('"', '""') + '"'),
        '--health-listen', $HealthListen
    )
    if (![string]::IsNullOrWhiteSpace($CertificatePath)) {
        $arguments += @('--cert', ('"' + (Resolve-FullPath $CertificatePath 'CertificatePath').Replace('"', '""') + '"'))
    }
    if (![string]::IsNullOrWhiteSpace($KeyPath)) {
        $arguments += @('--key', ('"' + (Resolve-FullPath $KeyPath 'KeyPath').Replace('"', '""') + '"'))
    }
}

if ($Uninstall) {
    if ($PSCmdlet.ShouldProcess($ServiceName, '删除 Windows 服务')) {
        & sc.exe stop $ServiceName | Out-Null
        & sc.exe delete $ServiceName | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "删除服务失败：$LASTEXITCODE" }
        Write-Host "已删除服务 $ServiceName" -ForegroundColor Green
    }
    return
}

if ($PSCmdlet.ShouldProcess($ServiceName, '创建 Windows 服务')) {
    # 没有包装器就不要创建：`sc.exe create` 会成功，但 `sc.exe start` 必然超时失败
    # （0x4201D4 无法响应启动请求），留下一个永远起不来的服务。
    if ([string]::IsNullOrWhiteSpace($ServiceWrapper)) {
        throw @'
服务端是普通控制台程序，没有 Windows 服务入口；SCM 不能直接启动它。
请用 -ServiceWrapper 指定一个包装器（NSSM / WinSW），或改用「计划任务 → 启动时运行」：
  schtasks /create /tn "LAN Chat Online" /tr "<binary> --mode online ..." /sc onstart /ru SYSTEM
'@
    }
    $wrapperPath = Resolve-FullPath $ServiceWrapper 'ServiceWrapper'
    if (!(Test-Path -LiteralPath $wrapperPath -PathType Leaf)) {
        throw "服务包装器不存在：$wrapperPath"
    }
    $createArgs = @(
        'create', $ServiceName,
        "binPath= `"$wrapperPath`" $binaryArgument $($arguments -join ' ')",
        'start= auto',
        'DisplayName= LAN Chat Online'
    )
    if (![string]::IsNullOrWhiteSpace($Account)) {
        $createArgs += "obj= $Account"
        if (![string]::IsNullOrWhiteSpace($Password)) {
            $createArgs += "password= $Password"
        }
    }
    & sc.exe @createArgs | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "创建服务失败：$LASTEXITCODE" }

    # 失败自动重启，与 systemd 的 Restart=on-failure 对齐。
    & sc.exe failure $ServiceName reset= 86400 actions= restart/2000/restart/5000/restart/10000 | Out-Null
    & sc.exe description $ServiceName 'LAN Chat online server (loopback health endpoint on ' + $HealthListen + ')' | Out-Null

    Write-Host "已创建服务 $ServiceName" -ForegroundColor Green
    Write-Host "健康检查：http://$HealthListen/healthz（仅本机可访问）"
    Write-Host "启动：sc.exe start $ServiceName"
}
