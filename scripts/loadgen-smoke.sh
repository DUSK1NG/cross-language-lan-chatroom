#!/usr/bin/env bash
# 本地压测冒烟：在环回上起一个临时在线版服务端，注册 loadtest 账号，
# 依次跑连接/登录/心跳/私信/群扇出/图片/离线堆积七类场景，最后停掉服务端。
#
# 只用于测试环境：loadgen 自身也强制 --confirm-test-only，且拒绝非环回目标。
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

host=127.0.0.1
port=${PORT:-19443}
health_port=${HEALTH_PORT:-19444}
workdir=${SMOKE_DIR:-target/loadgen-smoke}
duration=${SMOKE_DURATION:-4}

rm -rf "$workdir"
mkdir -p "$workdir"

cargo build --locked -q -p lan-chat-server -p lan-chat-loadgen

exe=""
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) exe=".exe" ;;
esac
server="$root/target/debug/lan-chat-server$exe"
loadgen="$root/target/debug/lan-chat-loadgen$exe"
[ -x "$server" ] || { echo "缺少 $server" >&2; exit 1; }
[ -x "$loadgen" ] || { echo "缺少 $loadgen" >&2; exit 1; }
command -v curl >/dev/null || { echo "需要 curl 来等待 /readyz" >&2; exit 1; }

# /CN= 会被 Git-for-Windows 的 MSYS 当成路径改写，必须关掉参数转换。
# 有些机器上的 OpenSSL 默认配置路径是坏的（例如 Conda 版指向 Common Files），
# 显式给一个空配置；Windows 原生的空设备名是 nul，不是 /dev/null。
openssl_conf=/dev/null
[ -n "$exe" ] && openssl_conf=nul
# rustls 只认 SAN，不看 CN，所以必须显式写 subjectAltName。
OPENSSL_CONF="$openssl_conf" MSYS2_ARG_CONV_EXCL='/CN=' openssl req -x509 \
  -newkey rsa:2048 -nodes -days 1 -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
  -keyout "$workdir/key.pem" -out "$workdir/cert.pem" 2>"$workdir/openssl.log"
if [ ! -s "$workdir/cert.pem" ] || [ ! -s "$workdir/key.pem" ]; then
  echo "自签证书生成失败，openssl 输出：" >&2
  cat "$workdir/openssl.log" >&2
  exit 1
fi

"$server" \
  --mode online \
  --listen "$host:$port" \
  --db "$workdir/online.db" \
  --cert "$workdir/cert.pem" \
  --key "$workdir/key.pem" \
  --health-listen "$host:$health_port" \
  --max-clients 512 \
  --max-preauth 512 \
  --max-preauth-per-ip 512 \
  --login-source-limit 100000 \
  --register-source-limit 1000 \
  >"$workdir/server.log" 2>&1 &
server_pid=$!
cleanup() {
  kill "$server_pid" 2>/dev/null || true
  wait "$server_pid" 2>/dev/null || true
}
trap cleanup EXIT

ready=""
for _ in $(seq 1 100); do
  if curl -fsS "http://$host:$health_port/readyz" >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 0.2
done
if [ -z "$ready" ]; then
  echo "服务端未就绪，日志：" >&2
  cat "$workdir/server.log" >&2
  exit 1
fi
echo "服务端已就绪：$host:$port（健康端点 $health_port）"

# 准备阶段：注册 4 个账号（来源限流默认 5 个 / 5 分钟，足够一次冒烟）。
# 注册结果不计入压测统计，账号是否真的建好由随后的 login 场景暴露。
set +e
"$loadgen" \
  --cert "$workdir/cert.pem" \
  --target "$host:$port" \
  --scenario connect \
  --connections 4 \
  --duration-secs 1 \
  --register \
  --max-error-rate 1 \
  --max-p99-ms 600000 \
  --confirm-test-only \
  >/dev/null
register_code=$?
set -e
[ "$register_code" -eq 0 ] || echo "警告：注册步骤退出码 $register_code（账号可能已在，或触发来源限流）" >&2

status=0
run() {
  local scenario=$1
  local connections=$2
  shift 2
  echo "== $scenario（$connections 个连接，${duration}s）"
  set +e
  "$loadgen" \
    --cert "$workdir/cert.pem" \
    --target "$host:$port" \
    --scenario "$scenario" \
    --connections "$connections" \
    --duration-secs "$duration" \
    --metrics-addr "$host:$health_port" \
    --require-ready \
    --min-free-bytes 1048576 \
    --confirm-test-only \
    --output "$workdir/$scenario.json" \
    "$@" >"$workdir/$scenario.stdout" 2>"$workdir/$scenario.stderr"
  local code=$?
  set -e
  if [ $code -eq 0 ]; then
    echo "   通过"
  else
    echo "   退出码 $code（2 = 阈值触发自动停止）" >&2
    cat "$workdir/$scenario.stderr" >&2
    status=1
  fi
  grep -E '"(attempted|failed|error_rate|p99_ms)"' "$workdir/$scenario.json" | tr -d ' ' | paste -sd' ' - || true
}

run login 2
run heartbeat 2 --heartbeat-ms 500
run dm 2
run group_fanout 4
run image 2
run offline_backlog 3 --backlog-count 20

echo "JSON 报表在 $workdir"
exit $status
