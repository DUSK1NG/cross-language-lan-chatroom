#!/usr/bin/env bash
# 渲染一个 LAN Chat 在线服务的 systemd unit 到 stdout。
#
# 只接受路径、监听地址和非秘密的额外参数。拒绝换行、控制字符、凭据形状的字符串，
# 避免把秘密（或注入的 unit 指令）写进 /etc/systemd/system。
set -euo pipefail

usage() {
    cat <<'EOF'
用法: render-systemd-unit.sh --service NAME --binary PATH --db PATH \
        --tls-cert-source PATH --tls-key-source PATH --health-listen ADDR \
        [--extra-args ARGS] [--user NAME] [--state-directory PATH]

所有 --*-source 都是宿主机上已存在的只读文件路径；内容不会写进 unit。
输出到 stdout，由调用方重定向后安装。
EOF
}

service=""
binary=""
db=""
cert=""
key=""
health=""
extra=""
user=""
state_directory=""

while [ $# -gt 0 ]; do
    case "$1" in
        --service) service="${2-}"; shift 2 ;;
        --binary) binary="${2-}"; shift 2 ;;
        --db) db="${2-}"; shift 2 ;;
        --tls-cert-source) cert="${2-}"; shift 2 ;;
        --tls-key-source) key="${2-}"; shift 2 ;;
        --health-listen) health="${2-}"; shift 2 ;;
        --extra-args) extra="${2-}"; shift 2 ;;
        --user) user="${2-}"; shift 2 ;;
        --state-directory) state_directory="${2-}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "未知参数: $1" >&2; usage >&2; exit 2 ;;
    esac
done

fail() { echo "错误: $1" >&2; exit 1; }

[ -n "$service" ] || fail "缺少 --service"
[ -n "$binary" ] || fail "缺少 --binary"
[ -n "$db" ] || fail "缺少 --db"
[ -n "$cert" ] || fail "缺少 --tls-cert-source"
[ -n "$key" ] || fail "缺少 --tls-key-source"
[ -n "$health" ] || fail "缺少 --health-listen"

# unit 名只允许字母数字、点和横线。
case "$service" in
    *[!A-Za-z0-9.-]*) fail "服务名只能包含字母、数字、点和横线: $service" ;;
esac

# 每个值必须是单行、无控制字符，且不能把 Systemd 指令注入进来。
check_value() {
    local name="$1" value="$2"
    case "$value" in
        *$'\n'*|*$'\r'*|*$'\t'*) fail "$name 不能包含换行或制表符" ;;
    esac
    # 只允许可打印 ASCII 范围内的安全字符。
    case "$value" in
        *[!\ -~]*) fail "$name 含非 ASCII 或控制字符" ;;
    esac
}

for pair in "service:$service" "binary:$binary" "db:$db" "cert:$cert" "key:$key" "health:$health" "extra:$extra" "user:$user" "state-directory:$state_directory"; do
    check_value "${pair%%:*}" "${pair#*:}"
done

# 秘密形状的字符串一律拒绝：调用方应该传路径，而不是内容。
for pair in "binary:$binary" "db:$db" "cert:$cert" "key:$key" "extra:$extra" "state-directory:$state_directory"; do
    value="${pair#*:}"
    case "$value" in
        *"PRIVATE KEY"*) fail "${pair%%:*} 看起来是私钥内容；只允许传路径" ;;
        *"password="*|*"token="*|*"secret="*) fail "${pair%%:*} 看起来包含凭据；只允许传路径" ;;
    esac
done

# 健康端点必须是 loopback。服务端只解析数字 SocketAddr，`localhost:` 会在启动时被拒绝。
case "$health" in
    127.*|\[::1\]:*) : ;;
    *) fail "健康端点只允许 127.0.0.0/8 或 [::1] 地址: $health" ;;
esac

[ -f "$cert" ] || echo "警告: 证书源 $cert 尚不存在（安装前必须就位）" >&2
[ -f "$key" ] || echo "警告: 私钥源 $key 尚不存在（安装前必须就位）" >&2

if [ -z "$state_directory" ]; then
    state_directory="$(dirname "$db")"
fi
state_directory="${state_directory%/}"

cat <<EOF
[Unit]
Description=LAN Chat online server ($service)
Documentation=https://github.com/DUSK1NG/cross-language-lan-chatroom
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EOF

if [ -n "$user" ]; then
    echo "User=$user"
    echo "Group=$user"
else
    echo "DynamicUser=yes"
fi

case "$state_directory" in
    /var/lib/*)
        state_name="${state_directory#/var/lib/}"
        echo "StateDirectory=$state_name"
        echo "StateDirectoryMode=0700"
        ;;
    *)
        echo "ReadWritePaths=$state_directory"
        ;;
esac

cat <<EOF
LoadCredential=tls-cert:$cert
LoadCredential=tls-key:$key
Environment=CHAT_TLS_CERT=/run/credentials/%n/tls-cert
Environment=CHAT_TLS_KEY=/run/credentials/%n/tls-key
ExecStart=$binary --mode online --listen 0.0.0.0:8888 --db $db --health-listen $health${extra:+ $extra}
Restart=on-failure
RestartSec=2
TimeoutStopSec=30
NoNewPrivileges=true
PrivateTmp=true
PrivateDevices=true
ProtectSystem=strict
ProtectHome=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
RestrictNamespaces=true
LockPersonality=true
MemoryDenyWriteExecute=true
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF
