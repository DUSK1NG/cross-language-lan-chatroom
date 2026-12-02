#!/usr/bin/env bash
printf '%s\n' 'DISABLED: restore drill has unresolved data-loss and verification defects; do not use.' >&2
exit 1
# 恢复演练：把一份**真实**加密归档完整走一遍「校验 -> 解密 -> 成员审查 -> 解包 -> 恢复 ->
# 用另一端口起服务 -> 冒烟（含响应特征核对）-> 清理明文 -> 记录 RTO/RPO」，并把结果写成 Markdown 记录。
#
# 这个脚本不产生结论，只产生事实：任何一步失败都会以非零退出并在记录里写 FAILED。
# RTO = 从开始到 `/readyz` 返回 200（且响应特征与内部 health 端点相符）的墙钟时间（不含人工决策时间）。
# RPO = 演练时刻与备份里最后一条消息的时间差（越小越好；它衡量「这份备份有多旧」）。
#
# 安全约束（缺证据一律故障关闭，不判 PASS）：
#   * 归档成员必须是单一时间戳目录下的普通文件/目录；绝对路径、`..`、反斜杠、控制字符、
#     符号链接、硬链接、设备/FIFO 一律拒绝，且**在解包之前**就拒绝。
#   * 没有 sqlite3、或任一必需查询失败 → FAIL（不能 skipped 后整体 PASS）。
#   * 只验证 online 部署：恢复库 `server_mode` 必须是 `online`，并以 `--mode online` 起服务。
#   * 探活必须在 `timeout` 保护下进行，并核对响应特征（`/healthz` 与 `/readyz` 的状态码、
#     Content-Type、固定响应体）。注意：端口空闲 + 固定响应体**只能**说明「监听方返回了与内部
#     health 端点一致的响应」，**不能**在密码学意义上证明该进程就是本次启动的二进制；这里只是
#     排除「别人的 200」这类明显不符的情况，属于启发式核对，不是身份证明。端口在启动前已被
#     占用、或无法在超时内取得相符响应 → FAIL（故障关闭）。
#   * 解密后的明文（payload/unpacked/restored/私钥）必须删除并复验；清理失败以非零退出。
#   * `--report` 采用**独占创建**：目标已存在（旧记录、归档、密钥或任何生产文件）一律拒绝，
#     既不截断也不覆盖；内容先写到同目录临时文件，再用硬链接原子发布，因此并发运行中
#     只有一个能落地，另一个失败且不会留下半份记录。记录生成失败时不会出现任何 PASS 报告。
#
# 退出码：0 通过，1 参数/环境错误，2 演练失败（含明文清理失败、记录发布失败）。
set -euo pipefail
umask 077

PROG=${0##*/}
die() { printf '%s: 错误: %s\n' "$PROG" "$*" >&2; exit 1; }
info() { printf '%s: %s\n' "$PROG" "$*"; }
step() { printf '%s: [%s] %s\n' "$PROG" "$(date -u +%H:%M:%SZ)" "$*"; }

usage() {
    cat <<'EOF'
用法: restore-drill.sh --backup-tool PATH --server-binary PATH --age-identity PATH \
                       --backup-root DIR --work-dir DIR --report FILE [选项]

必填:
  --backup-tool PATH      lan-chat-backup 可执行文件
  --server-binary PATH    lan-chat-server（或 lan-chat-online）可执行文件；本脚本只验证
                          online 模式（恢复库必须是 server_mode=online）
  --age-identity PATH     age 私钥文件（解密用）
  --backup-root DIR       加密归档所在目录
  --work-dir DIR          演练工作目录的父目录；每次演练在它下面用 mktemp 新建唯一子目录，
                          只清理该子目录（父目录里已有的内容不会被删除）
  --report FILE           输出的 Markdown 记录路径（例如 docs/drills/2026-12.md）
                          只新建、不覆盖：目标已存在则报错退出（退出码 1），绝不会
                          截断、追加或替换已有文件（含归档、密钥与生产文件）。

选项:
  --archive FILE          指定归档；省略时取 backup-root 下最新的 *.tar.age
  --port PORT             演练服务监听端口（默认 18888，只绑 127.0.0.1）
  --health-port PORT      演练健康端点端口（默认 18889）
  --ready-timeout SECS    等待 /readyz 就绪的总超时（默认 60）
  --probe-timeout SECS    单次探活连接/读取的超时（默认 5，且不超过 --ready-timeout）
  --max-age-hours N       归档年龄上限，超过即判定备份过旧（默认 24）
  --login-smoke-command C 可选：拿到一个「host port」参数后执行的外部登录冒烟命令，
                          退出 0 视为通过。没有它时只做数据库与健康端点冒烟。
  --keep-work             演练结束后保留工作目录（其中含明文，排查完请自行删除）
  -h, --help              显示本帮助
EOF
}

backup_tool=""
server_binary=""
age_identity=""
backup_root=""
work_parent=""
report=""
archive=""
port=18888
health_port=18889
ready_timeout=60
probe_timeout=5
max_age_hours=24
login_smoke=""
keep_work=0
# 每次演练独占的唯一子目录；cleanup 只删它，绝不删用户给的 --work-dir。
run_dir=""
work_dir=""
# run_dir 里放一个哨兵文件，确认这个目录确实由本次运行创建后才递归删除。
RUN_SENTINEL=".restore-drill-run"
server_pid=""
archive_top=""

while [ $# -gt 0 ]; do
    case "$1" in
        --backup-tool) [ $# -ge 2 ] || die "--backup-tool 需要参数"; backup_tool="$2"; shift 2 ;;
        --server-binary) [ $# -ge 2 ] || die "--server-binary 需要参数"; server_binary="$2"; shift 2 ;;
        --age-identity) [ $# -ge 2 ] || die "--age-identity 需要参数"; age_identity="$2"; shift 2 ;;
        --backup-root) [ $# -ge 2 ] || die "--backup-root 需要参数"; backup_root="$2"; shift 2 ;;
        --work-dir) [ $# -ge 2 ] || die "--work-dir 需要参数"; work_parent="$2"; shift 2 ;;
        --report) [ $# -ge 2 ] || die "--report 需要参数"; report="$2"; shift 2 ;;
        --archive) [ $# -ge 2 ] || die "--archive 需要参数"; archive="$2"; shift 2 ;;
        --port) [ $# -ge 2 ] || die "--port 需要参数"; port="$2"; shift 2 ;;
        --health-port) [ $# -ge 2 ] || die "--health-port 需要参数"; health_port="$2"; shift 2 ;;
        --ready-timeout) [ $# -ge 2 ] || die "--ready-timeout 需要参数"; ready_timeout="$2"; shift 2 ;;
        --probe-timeout) [ $# -ge 2 ] || die "--probe-timeout 需要参数"; probe_timeout="$2"; shift 2 ;;
        --max-age-hours) [ $# -ge 2 ] || die "--max-age-hours 需要参数"; max_age_hours="$2"; shift 2 ;;
        --login-smoke-command) [ $# -ge 2 ] || die "--login-smoke-command 需要参数"; login_smoke="$2"; shift 2 ;;
        --keep-work) keep_work=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "未知参数: $1（--help 查看用法）" ;;
    esac
done

[ -n "$backup_tool" ] || die "缺少 --backup-tool"
[ -n "$server_binary" ] || die "缺少 --server-binary"
[ -n "$age_identity" ] || die "缺少 --age-identity"
[ -n "$backup_root" ] || die "缺少 --backup-root"
[ -n "$work_parent" ] || die "缺少 --work-dir"
[ -n "$report" ] || die "缺少 --report"

# 数字参数校验。旧的 `"$port:$--port"` 写法把值当成名字、把 `${numeric#*:}` 取成字面量，
# 于是每次调用都恒报错；这里改成「名字 值」的成对校验，并补上范围检查。
# 解析统一走 10 进制，避免 `08` 被当成八进制（bash 会报 value too great for base）。
require_uint() {
    local name="$1" value="$2" min="$3" max="$4"
    case "$value" in
        ''|*[!0-9]*) die "$name 必须是非负整数: $value" ;;
    esac
    local normalized="${value#"${value%%[!0]*}"}"
    [ -n "$normalized" ] || normalized=0
    [ "${#normalized}" -le 18 ] || die "$name 超出允许范围: $value"
    if [ "$normalized" -lt "$min" ] || [ "$normalized" -gt "$max" ]; then
        die "$name 必须在 $min..$max 之间: $value"
    fi
    printf '%s' "$normalized"
}

port="$(require_uint "--port" "$port" 1 65535)"
health_port="$(require_uint "--health-port" "$health_port" 1 65535)"
ready_timeout="$(require_uint "--ready-timeout" "$ready_timeout" 1 86400)"
probe_timeout="$(require_uint "--probe-timeout" "$probe_timeout" 1 300)"
max_age_hours="$(require_uint "--max-age-hours" "$max_age_hours" 0 876000)"
[ "$port" != "$health_port" ] || die "--port 与 --health-port 不能相同: $port"
# 单次探活不能比整体就绪预算还长，否则重试逻辑失效。
[ "$probe_timeout" -le "$ready_timeout" ] || probe_timeout="$ready_timeout"

[ -f "$backup_tool" ] || die "备份工具不存在: $backup_tool"
[ -f "$server_binary" ] || die "服务端二进制不存在: $server_binary"
[ -f "$age_identity" ] || die "age 私钥不存在: $age_identity"
[ -d "$backup_root" ] || die "归档目录不存在: $backup_root"

AGE_BIN="${AGE_BIN:-age}"
command -v "$AGE_BIN" >/dev/null 2>&1 || die "找不到 age（可用 AGE_BIN 指定路径）"
command -v tar >/dev/null 2>&1 || die "找不到 tar"
command -v sha256sum >/dev/null 2>&1 || die "找不到 sha256sum"
command -v find >/dev/null 2>&1 || die "找不到 find"
# 探活必须能被硬性超时截断；没有 timeout 就无法安全证明，拒绝继续（故障关闭）。
command -v timeout >/dev/null 2>&1 \
    || die "找不到 timeout（coreutils）：探活无法设置超时，拒绝在无保护状态下判定 PASS"

started_ns="$(date -u +%s%N)"
started_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

failures=()
mark_fail() { failures+=("$1"); info "FAILED: $1"; }

# ---- 探活：超时保护 + 响应特征核对 ----------------------------------------
# 核对「本服务」的响应特征：状态行 200、Content-Type 为 text/plain、响应体精确等于
# 本仓库 health.rs 的固定文案（/healthz -> ok，/readyz -> ready）。这排除「别人的 200」
# 之类的明显不符，但**不构成对监听进程身份的可信证明**（同一端口可能被冒名者返回同样
# 的响应）；它只是启发式核对，配合「启动前端口空闲」降低误判，而不是身份认证。
http_get() {
    # $1 端口, $2 路径, $3 输出文件；0=完成交换，非 0=连接/读取失败或超时
    local port="$1" path="$2" out="$3" st=0
    timeout -k 2 "$probe_timeout" bash -c '
        port="$1"; path="$2"; limit="$3"
        exec 3<>"/dev/tcp/127.0.0.1/$port" 2>/dev/null || exit 1
        printf "GET %s HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n" "$path" >&3 || exit 1
        while :; do
            line=""
            if IFS= read -r -t "$limit" line <&3; then
                printf "%s\n" "$line"
            else
                rc=$?
                [ "$rc" -gt 128 ] && exit 124
                break
            fi
        done
        exit 0
    ' _ "$port" "$path" "$probe_timeout" >"$out" 2>/dev/null || st=$?
    [ "$st" -eq 0 ]
}

# 端口是否已被占用：0=能连上（占用），1=连不上（空闲），2=连接悬而未决（无法证明）
tcp_busy() {
    local port="$1" st=0
    timeout -k 2 "$probe_timeout" bash -c 'exec 3<>"/dev/tcp/127.0.0.1/$1"' _ "$port" \
        >/dev/null 2>&1 || st=$?
    case "$st" in
        0) return 0 ;;
        124|137) return 2 ;;
        *) return 1 ;;
    esac
}

PROBE_STATUS=""
PROBE_BODY=""
parse_http() {
    local file="$1"
    PROBE_STATUS="$(awk 'NR==1 {print $2}' "$file" 2>/dev/null | tr -d '\r' || true)"
    PROBE_BODY="$(awk 'BEGIN { b = 0 } { sub(/\r$/, "") } !b && $0 == "" { b = 1; next } b { print }' \
        "$file" 2>/dev/null || true)"
}

PROBE_NOTE=""
probe_identity() {
    local port="$1" out="$work_dir/probe-health.$$" out2="$work_dir/probe-ready.$$"
    PROBE_NOTE=""
    if ! http_get "$port" /healthz "$out"; then
        PROBE_NOTE="/healthz 连接或读取失败/超时"
        return 1
    fi
    parse_http "$out"
    if [ "$PROBE_STATUS" != "200" ] || [ "$PROBE_BODY" != "ok" ]; then
        PROBE_NOTE="/healthz 响应特征不符（状态=${PROBE_STATUS:-无} 体=${PROBE_BODY:-无}）"
        return 1
    fi
    if ! grep -qi '^Content-Type: text/plain' "$out"; then
        PROBE_NOTE="/healthz 缺少 text/plain Content-Type"
        return 1
    fi
    if ! http_get "$port" /readyz "$out2"; then
        PROBE_NOTE="/readyz 连接或读取失败/超时"
        return 1
    fi
    parse_http "$out2"
    if [ "$PROBE_STATUS" != "200" ] || [ "$PROBE_BODY" != "ready" ]; then
        PROBE_NOTE="/readyz 响应特征不符（状态=${PROBE_STATUS:-无} 体=${PROBE_BODY:-无}）"
        return 1
    fi
    if ! grep -qi '^Content-Type: text/plain' "$out2"; then
        PROBE_NOTE="/readyz 缺少 text/plain Content-Type"
        return 1
    fi
    return 0
}

# ---- 工作区 ---------------------------------------------------------------
# `--work-dir` 是**父目录**，不是一个会被整体删除的目录。演练真正使用的是在它下面用
# mktemp 新建的唯一子目录 `$run_dir`；`cleanup` 只删这个子目录，所以哪怕用户传了
# `/`、`$HOME`、项目根目录或符号链接，也不会波及父目录里已有的任何东西。
[ -e "$work_parent" ] || die "--work-dir 不存在: $work_parent（请先创建，脚本不会替你建）"
if [ -L "$work_parent" ]; then
    die "--work-dir 不能是符号链接: $work_parent"
fi
[ -d "$work_parent" ] || die "--work-dir 不是目录: $work_parent"
work_parent_real="$(cd "$work_parent" && pwd -P)" || die "无法解析 --work-dir: $work_parent"
if [ -L "$work_parent_real" ]; then
    die "--work-dir 解析后仍是符号链接: $work_parent_real"
fi

backup_root_real="$(cd "$backup_root" && pwd -P)" || die "无法解析 --backup-root: $backup_root"

# 演练子目录不能落在备份根里面，也不能是它的祖先。
case "$work_parent_real/" in
    "$backup_root_real"/*) die "--work-dir 不能位于 --backup-root 内: $work_parent_real" ;;
esac
case "$backup_root_real/" in
    "$work_parent_real"/*) die "--backup-root 不能位于 --work-dir 内: $backup_root_real" ;;
esac
[ "$work_parent_real" != "$(cd / && pwd -P)" ] || die "--work-dir 不能是文件系统根: $work_parent_real"

# --report 只新建、不覆盖。这一层是「早失败」：在动归档/解密之前就拒绝明显不可用的目标，
# 避免演练跑完整轮之后才发现写不出记录。真正的并发防护在最后发布时用硬链接独占完成
# （见第 10 节），因为此刻到发布之间目标仍可能被别人创建——那时同样拒绝，不覆盖。
[ ! -L "$report" ] || die "--report 不能是符号链接: $report"
[ ! -d "$report" ] || die "--report 指向目录: $report"
[ ! -e "$report" ] || die "--report 目标已存在，拒绝覆盖: $report（请换一个新路径或先移走旧记录）"
report_dir="$(dirname "$report")"
mkdir -p "$report_dir" || die "无法创建 --report 所在目录: $report_dir"
report_dir_real="$(cd "$report_dir" && pwd -P)" || die "无法解析 --report 所在目录: $report_dir"
report="$report_dir_real/${report##*/}"
[ ! -L "$report" ] || die "--report 不能是符号链接: $report"
[ ! -d "$report" ] || die "--report 指向目录: $report"
[ ! -e "$report" ] || die "--report 目标已存在，拒绝覆盖: $report"
# 早探测：在目标目录里建一个临时文件再删掉，确认确实可写；不可写就立刻退出（环境错误），
# 而不是跑完整轮演练后才发现记录发布不出去。
report_probe="$(mktemp "$report_dir/.restore-drill-probe.XXXXXXXXXX")" \
    || die "--report 所在目录不可写: $report_dir"
rm -f -- "$report_probe" 2>/dev/null || die "无法删除 --report 目录探测文件: $report_probe"

# mktemp -d 在同一父目录下并发调用不会撞名；`--` 用绝对路径传参，避免 `-` 开头的名字被当选项。
run_dir="$(mktemp -d "$work_parent_real/lan-chat-drill-XXXXXXXXXX")" || die "无法在 $work_parent_real 下创建演练子目录"
printf '%s\n' "created by restore-drill.sh $$" >"$run_dir/$RUN_SENTINEL" || die "无法写入演练子目录哨兵: $run_dir"
work_dir="$run_dir"
info "演练子目录: $work_dir（父目录 $work_parent_real 不会被删除）"

# ---- 清理 -----------------------------------------------------------------
stop_server() {
    [ -n "$server_pid" ] || return 0
    if kill -0 "$server_pid" 2>/dev/null; then
        kill "$server_pid" 2>/dev/null || true
        local waited=0
        while [ "$waited" -lt 50 ]; do
            kill -0 "$server_pid" 2>/dev/null || break
            sleep 0.1 2>/dev/null || sleep 1
            waited=$((waited + 1))
        done
        kill -9 "$server_pid" 2>/dev/null || true
    fi
    wait "$server_pid" 2>/dev/null || true
    server_pid=""
}

# 删除所有由本次演练产生的明文：解密负载、解包树、恢复树、TLS 私钥；随后复扫残留。
# 返回非零表示明文可能仍在磁盘上——调用方必须把它当成失败。
scrub_plaintext() {
    local path rc=0
    for path in \
        "$work_dir/payload.tar" \
        "$work_dir/unpacked" \
        "$work_dir/restored" \
        "$work_dir/tls/key.pem"; do
        [ -e "$path" ] || continue
        if ! rm -rf -- "$path" 2>/dev/null; then
            printf '%s: 错误: 无法删除明文: %s\n' "$PROG" "$path" >&2
            rc=1
            continue
        fi
        if [ -e "$path" ]; then
            printf '%s: 错误: 明文仍然存在: %s\n' "$PROG" "$path" >&2
            rc=1
        fi
    done
    if [ "$rc" -eq 0 ] && [ -d "$work_dir" ]; then
        if find "$work_dir" \( -name '*.db' -o -name '*.db-wal' -o -name '*.db-shm' -o -name 'key.pem' \) \
            -print -quit 2>/dev/null | grep -q .; then
            printf '%s: 错误: 明文残留（数据库或私钥）: %s\n' "$PROG" "$work_dir" >&2
            rc=1
        fi
    fi
    return "$rc"
}

cleanup_done=0
cleanup() {
    local status=$?
    if [ "$cleanup_done" -eq 1 ]; then
        exit "$status"
    fi
    cleanup_done=1
    stop_server
    if [ -n "$run_dir" ] && [ -d "$run_dir" ] && [ "$keep_work" -eq 0 ]; then
        if ! scrub_plaintext; then
            printf '%s: 错误: 明文清理失败；工作目录可能残留敏感数据: %s\n' "$PROG" "$run_dir" >&2
            [ "$status" -eq 0 ] && status=2
        fi
        if [ -f "$run_dir/$RUN_SENTINEL" ]; then
            if ! rm -rf "$run_dir" 2>/dev/null || [ -e "$run_dir" ]; then
                printf '%s: 错误: 无法删除演练子目录: %s\n' "$PROG" "$run_dir" >&2
                [ "$status" -eq 0 ] && status=2
            fi
        else
            # 哨兵不在：不能确认这个目录仍由本次运行拥有，宁可不删，但必须非零退出。
            printf '%s: 错误: 演练子目录哨兵缺失，拒绝递归删除: %s\n' "$PROG" "$run_dir" >&2
            [ "$status" -eq 0 ] && status=2
        fi
    fi
    exit "$status"
}
trap cleanup EXIT

# ---- 归档选择与路径校验 ----------------------------------------------------
if [ -z "$archive" ]; then
    archive="$(find "$backup_root_real" -maxdepth 1 -type f -name '*.tar.age' -print 2>/dev/null \
        | LC_ALL=C sort | tail -n 1)"
fi
[ -n "$archive" ] || die "在 $backup_root 下找不到 *.tar.age 归档"
# 归档本身也不许是链接：否则「校验的和解密到的」可能不是同一个文件。
[ ! -L "$archive" ] || die "归档不能是符号链接: $archive"
[ -f "$archive" ] || die "归档不存在或不是普通文件: $archive"
archive_dir_real="$(cd "$(dirname "$archive")" && pwd -P)" || die "无法解析归档目录: $archive"
archive="$archive_dir_real/${archive##*/}"
[ ! -L "$archive" ] || die "归档不能是符号链接: $archive"
[ -f "$archive" ] || die "归档不存在或不是普通文件: $archive"
case "$backup_root_real" in
    /) ;;
    *)
        case "$archive/" in
            "$backup_root_real"/*) ;;
            *) die "归档必须位于 --backup-root 内: $archive" ;;
        esac
        ;;
esac

archive_name="${archive##*/}"
archive_age_hours=""
if arc_mtime="$(date -u -r "$archive" +%s 2>/dev/null)"; then
    archive_age_hours=$(( ($(date -u +%s) - arc_mtime) / 3600 ))
fi

# ---- 1. 校验和 -------------------------------------------------------------
step "校验归档校验和"
check_state="skipped"
sha_file="$archive.sha256"
if [ -L "$sha_file" ] || [ ! -f "$sha_file" ]; then
    check_state="missing"
    mark_fail "缺少校验和文件: $sha_file"
else
    expected="$(awk 'NR==1 {print $1}' "$sha_file" 2>/dev/null || true)"
    if ! printf '%s' "$expected" | grep -Eq '^[0-9a-fA-F]{64}$'; then
        check_state="malformed"
        mark_fail "校验和文件格式非法: $sha_file"
    else
        actual=""
        if ! actual="$(sha256sum -- "$archive" 2>"$work_dir/sha256.err" | awk '{print $1}')" \
            || [ -z "$actual" ]; then
            check_state="failed"
            mark_fail "无法计算归档校验和（见 $work_dir/sha256.err）"
        elif [ "$expected" = "$actual" ]; then
            check_state="ok"
            info "sha256 匹配: $actual"
        else
            check_state="mismatch"
            mark_fail "归档校验和不匹配（期望 $expected，实际 $actual）"
        fi
    fi
fi

# ---- 2. 解密 ---------------------------------------------------------------
decrypt_state="skipped"
payload="$work_dir/payload.tar"
if [ "$check_state" = "ok" ]; then
    step "解密归档"
    if "$AGE_BIN" -d -i "$age_identity" -o "$payload" "$archive" 2>"$work_dir/age.log"; then
        if [ -s "$payload" ] && [ ! -L "$payload" ]; then
            decrypt_state="ok"
        else
            decrypt_state="failed"
            mark_fail "解密输出为空或不是普通文件: $payload"
        fi
    else
        decrypt_state="failed"
        mark_fail "age 解密失败（见 $work_dir/age.log）"
    fi
fi

# ---- 3. 归档成员审查（解包之前）-------------------------------------------
# 只接受「单一时间戳顶层目录 + 普通文件/目录」。任何绝对路径、`..`、反斜杠、控制字符、
# 符号链接、硬链接、设备/FIFO 都在这里拒绝；即便校验和通过，恶意归档也进不了解包阶段。
validate_archive() {
    local payload="$1"
    local listing="$work_dir/members.txt"
    local verbose="$work_dir/members.verbose.txt"
    local name comp line type first="" count_names=0 count_verbose=0
    local oldifs=""
    local -a comps=()
    archive_top=""

    tar -tf "$payload" >"$listing" 2>"$work_dir/members.err" || return 1
    [ -s "$listing" ] || return 1
    while IFS= read -r name || [ -n "$name" ]; do
        [ -n "$name" ] || return 1
        while [ "${name%/}" != "$name" ]; do name="${name%/}"; done
        [ -n "$name" ] || return 1
        case "$name" in
            /*|\\*|[A-Za-z]:*) return 1 ;;
        esac
        case "$name" in
            *\\*) return 1 ;;
            *[[:cntrl:]]*) return 1 ;;
        esac
        oldifs="$IFS"
        comps=()
        IFS='/'
        read -r -a comps <<<"$name"
        IFS="$oldifs"
        [ "${#comps[@]}" -gt 0 ] || return 1
        for comp in "${comps[@]}"; do
            case "$comp" in
                ''|.|..) return 1 ;;
            esac
        done
        if [ -z "$first" ]; then
            first="${comps[0]}"
        else
            [ "$first" = "${comps[0]}" ] || return 1
        fi
        count_names=$((count_names + 1))
    done <"$listing"

    # 顶层目录必须是备份工具使用的时间戳格式，避免把任意 tar 当备份。
    case "$first" in
        [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]-[0-9][0-9]-[0-9][0-9]Z) ;;
        *) return 1 ;;
    esac

    tar -tvf "$payload" >"$verbose" 2>>"$work_dir/members.err" || return 1
    while IFS= read -r line || [ -n "$line" ]; do
        type="${line:0:1}"
        case "$type" in
            -|d) ;;
            *) return 1 ;;
        esac
        count_verbose=$((count_verbose + 1))
    done <"$verbose"
    [ "$count_verbose" -eq "$count_names" ] || return 1

    archive_top="$first"
    return 0
}

members_state="skipped"
if [ "$decrypt_state" = "ok" ]; then
    step "校验归档成员（拒绝路径穿越、链接与特殊文件）"
    if validate_archive "$payload"; then
        members_state="ok"
    else
        members_state="invalid"
        mark_fail "归档成员校验失败（路径穿越/链接/非法成员），拒绝解包"
    fi
fi

# ---- 4. 解包 + 校验 --------------------------------------------------------
verify_state="skipped"
snapshot=""
if [ "$members_state" = "ok" ]; then
    step "解包并校验备份内容"
    unpacked="$work_dir/unpacked"
    mkdir -p "$unpacked"
    if ! tar -xf "$payload" -C "$unpacked" --no-same-owner --no-same-permissions \
        2>"$work_dir/tar-extract.err"; then
        verify_state="failed"
        mark_fail "解包失败（见 $work_dir/tar-extract.err）"
    else
        # 解包后再次确认：不允许任何链接或特殊文件落地。
        if find "$unpacked" -mindepth 1 \
            \( -type l -o -type p -o -type s -o -type b -o -type c \) -print -quit \
            2>/dev/null | grep -q .; then
            verify_state="failed"
            mark_fail "解包结果包含符号链接或特殊文件"
        else
            top_entries="$(find "$unpacked" -mindepth 1 -maxdepth 1 -print 2>/dev/null | awk 'END {print NR}')"
            snapshot="$unpacked/$archive_top"
            if [ "$top_entries" != "1" ] || [ ! -d "$snapshot" ] || [ -L "$snapshot" ]; then
                verify_state="failed"
                mark_fail "解包结果不是单一顶层目录"
            else
                unpacked_real="$(cd "$unpacked" && pwd -P)"
                snapshot_real="$(cd "$snapshot" && pwd -P)"
                case "$snapshot_real/" in
                    "$unpacked_real"/*) ;;
                    *)
                        verify_state="failed"
                        mark_fail "解包目录越界: $snapshot_real"
                        ;;
                esac
                if [ "$verify_state" != "failed" ] \
                    && "$backup_tool" verify --backup "$snapshot" >"$work_dir/verify.log" 2>&1; then
                    verify_state="ok"
                elif [ "$verify_state" != "failed" ]; then
                    verify_state="failed"
                    mark_fail "lan-chat-backup verify 失败（见 $work_dir/verify.log）"
                fi
            fi
        fi
    fi
fi
verified_ns="$(date -u +%s%N)"

# ---- 5. 恢复 ---------------------------------------------------------------
restore_state="skipped"
restored_root="$work_dir/restored"
restored_db="$restored_root/chat.db"
if [ "$verify_state" = "ok" ]; then
    step "恢复到临时目录"
    mkdir -p "$restored_root"
    if ! "$backup_tool" restore --backup "$snapshot" --target-root "$restored_root" --replace-stopped \
        >"$work_dir/restore.log" 2>&1; then
        restore_state="failed"
        mark_fail "restore 失败（见 $work_dir/restore.log）"
    elif [ -L "$restored_db" ] || [ ! -f "$restored_db" ]; then
        restore_state="failed"
        mark_fail "恢复结果缺少普通文件 chat.db（或它是符号链接）"
    elif ! "$backup_tool" verify --backup "$restored_root" >>"$work_dir/restore.log" 2>&1; then
        restore_state="failed"
        mark_fail "恢复后的目录未通过 verify"
    else
        restore_state="ok"
    fi
fi
restored_ns="$(date -u +%s%N)"

# ---- 6. 用另一端口起服务，并核对健康端点响应特征 --------------------------
serve_state="skipped"
ready_ok=0
probe_note=""
if [ "$restore_state" = "ok" ]; then
    # 启动前确认两个端口都空闲。若已有进程监听，后面拿到的 200 很可能来自别的进程，
    # 无法归因于本次启动的服务——直接失败，而不是把别人的服务当成自己的。
    port_state="free"
    for p in "$port" "$health_port"; do
        busy=0
        tcp_busy "$p" || busy=$?
        if [ "$busy" -eq 0 ]; then
            port_state="busy"
            probe_note="127.0.0.1:$p 已有进程监听，无法确认后续响应来自本次演练服务"
            break
        elif [ "$busy" -eq 2 ]; then
            port_state="unknown"
            probe_note="127.0.0.1:$p 连接悬而未决，无法确认端口空闲"
            break
        fi
    done
    if [ "$port_state" != "free" ]; then
        serve_state="failed"
        mark_fail "$probe_note"
    else
        step "在 127.0.0.1:$port 起演练服务（健康端点 127.0.0.1:$health_port）"
        mkdir -p "$work_dir/tls"
        # Git-for-Windows 的 MSYS 运行时会把 `-subj "/CN=..."` 里的 `/CN=...` 当成路径重写
        # 成 `C:/Program Files/Git/CN=...`，openssl 随即报 subject 格式错误。只排除 `/CN=`
        # 这一段即可，其余参数（含 -keyout 的路径）保持正常转换。在 Linux 上该变量是空操作。
        if MSYS2_ARG_CONV_EXCL='/CN=' openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
            -subj "/CN=lan-chat-drill" \
            -keyout "$work_dir/tls/key.pem" -out "$work_dir/tls/cert.pem" >/dev/null 2>&1; then
            "$server_binary" --mode online \
                --listen "127.0.0.1:$port" \
                --db "$restored_db" \
                --cert "$work_dir/tls/cert.pem" \
                --key "$work_dir/tls/key.pem" \
                --health-listen "127.0.0.1:$health_port" \
                >"$work_dir/server.log" 2>&1 &
            server_pid=$!
            deadline=$(( $(date -u +%s) + ready_timeout ))
            probe_note="在 ${ready_timeout}s 内未取得与 health 端点相符的响应"
            while :; do
                if ! kill -0 "$server_pid" 2>/dev/null; then
                    probe_note="演练服务在就绪前退出"
                    break
                fi
                if probe_identity "$health_port"; then
                    ready_ok=1
                    probe_note=""
                    break
                fi
                probe_note="$PROBE_NOTE"
                [ "$(date -u +%s)" -lt "$deadline" ] || break
                sleep 1
            done
            if [ "$ready_ok" -eq 1 ]; then
                serve_state="ok"
            else
                serve_state="failed"
                mark_fail "/readyz 未通过：${probe_note:-超时}（见 $work_dir/server.log）"
            fi
        else
            serve_state="failed"
            mark_fail "无法生成演练用自签证书（需要 openssl）"
        fi
    fi
fi
ready_ns="$(date -u +%s%N)"

# ---- 7. 冒烟 ---------------------------------------------------------------
smoke_state="skipped"
accounts=""
messages=""
last_message_at=""
stored_mode=""
if [ "$ready_ok" -eq 1 ]; then
    step "冒烟：数据库完整性与关键表（仅 online 模式）"
    # 逐条查询都要拿到「真实结果 + 退出码」。旧写法用 `|| echo '?'` 把查询失败吞成占位符，
    # 于是 sqlite3 报错、表缺失、库打不开全都变成「看起来正常」，最后仍然 PASS——
    # 这正是「证据不足的成功结果」。这里失败一律 mark_fail。
    sqlite_query() {
        local db="$1" sql="$2" name="$3" out="" status=0
        out="$(sqlite3 -batch "$db" "$sql" 2>"$work_dir/sqlite-error.log")" || status=$?
        if [ "$status" -ne 0 ]; then
            printf -v "$name" '%s' ''
            return 1
        fi
        printf -v "$name" '%s' "$out"
        return 0
    }
    is_count() { case "$1" in ''|*[!0-9]*) return 1 ;; esac; return 0; }
    smoke_ok=1

    if ! command -v sqlite3 >/dev/null 2>&1; then
        # 没有 sqlite3 就没有任何数据库层证据；这不是「跳过」，是「没验证」，不能 PASS。
        smoke_state="failed"
        mark_fail "本机没有 sqlite3，数据库冒烟无法执行；证据不足，不得判 PASS（安装 sqlite3 后重跑）"
    else
        if sqlite_query "$restored_db" 'PRAGMA integrity_check;' integrity \
            && [ "$integrity" = 'ok' ]; then
            :
        else
            smoke_ok=0
            mark_fail "恢复库 integrity_check 未返回 ok: ${integrity:-<无输出或查询失败>}"
        fi
        # 本演练只验证 online 部署：库里的 server_mode 必须是 online。
        # 表缺失或值不是 online（例如 LAN 备份）都算证据不符，直接失败。
        if sqlite_query "$restored_db" 'SELECT mode FROM server_mode WHERE id=1;' stored_mode \
            && [ "$stored_mode" = 'online' ]; then
            :
        else
            smoke_ok=0
            mark_fail "恢复库不是 online 模式（server_mode=${stored_mode:-<无>}）；本脚本只验证 online 部署"
        fi
        if sqlite_query "$restored_db" 'SELECT COUNT(*) FROM accounts;' accounts \
            && is_count "$accounts"; then
            :
        else
            smoke_ok=0
            accounts=""
            mark_fail "必需查询失败或结果不是数字：SELECT COUNT(*) FROM accounts（见 $work_dir/sqlite-error.log）"
        fi
        if sqlite_query "$restored_db" 'SELECT COUNT(*) FROM chat_messages;' messages \
            && is_count "$messages"; then
            :
        else
            smoke_ok=0
            messages=""
            mark_fail "必需查询失败或结果不是数字：SELECT COUNT(*) FROM chat_messages（见 $work_dir/sqlite-error.log）"
        fi
        # 空表时 MAX(created_at) 合法地返回空串；这里只判「查询本身是否成功」。
        if sqlite_query "$restored_db" \
            "SELECT COALESCE(MAX(created_at),'') FROM chat_messages;" last_message_at; then
            :
        else
            smoke_ok=0
            last_message_at=""
            mark_fail "必需查询失败：chat_messages 最后消息时间（见 $work_dir/sqlite-error.log）"
        fi
        if [ "$smoke_ok" -eq 1 ]; then
            smoke_state="ok"
        else
            smoke_state="failed"
        fi
    fi

    if [ -n "$login_smoke" ]; then
        step "冒烟：外部登录命令"
        if "$login_smoke" 127.0.0.1 "$port"; then
            smoke_state="${smoke_state}_login-ok"
        else
            mark_fail "外部登录冒烟命令失败"
            smoke_state="${smoke_state}_login-failed"
        fi
    fi
fi

# ---- 8. 停止服务 + 清理明文（失败即非零）----------------------------------
step "停止演练服务并清理明文"
stop_server
cleanup_state="skipped"
if [ "$keep_work" -eq 1 ]; then
    cleanup_state="kept"
    info "--keep-work：保留工作目录；其中包含解密后的明文，排查完请自行删除 $work_dir"
else
    if scrub_plaintext; then
        cleanup_state="ok"
    else
        cleanup_state="failed"
        mark_fail "明文清理失败：解密负载/恢复库/私钥可能仍残留在 $work_dir"
    fi
fi

# ---- 9. 指标 ---------------------------------------------------------------
finished_ns="$(date -u +%s%N)"
rto_ms=$(( (ready_ns - started_ns) / 1000000 ))
verify_ms=$(( (verified_ns - started_ns) / 1000000 ))
restore_ms=$(( (restored_ns - verified_ns) / 1000000 ))
rpo_seconds=""
if [ -n "$last_message_at" ]; then
    if last_epoch="$(date -u -d "$last_message_at" +%s 2>/dev/null)"; then
        rpo_seconds=$(( $(date -u +%s) - last_epoch ))
    fi
fi
if [ -z "$archive_age_hours" ]; then
    mark_fail "无法读取归档修改时间，不能确认归档年龄"
elif [ "$archive_age_hours" -gt "$max_age_hours" ]; then
    mark_fail "归档已 ${archive_age_hours} 小时，超过上限 ${max_age_hours} 小时"
fi

overall="PASS"
[ "${#failures[@]}" -eq 0 ] || overall="FAILED"

# ---- 10. 写记录（独占创建，绝不覆盖）--------------------------------------
# 两步走：
#   1) 把整份记录写进同目录下的 mktemp 临时文件（唯一文件名，O_EXCL，权限 0600）；
#   2) 用 `ln` 把临时文件硬链接到 --report。硬链接在目标已存在时**原子失败**（不会像
#      `mv`/重定向那样静默覆盖），因此并发运行中只有一个能成功发布，另一个非零退出。
# 目标目录必须在同一文件系统（临时文件就建在它里面），硬链接才成立；不成立即失败，
# 不会退化成覆盖。任何一步失败：删除临时文件、以 2 退出、**不产生任何 PASS 报告**。
write_report() {
    local tmp="" link_err="$work_dir/report-link.err"
    tmp="$(mktemp "$report_dir/.restore-drill-report.XXXXXXXXXX")" || {
        printf '%s: 错误: 无法在 %s 创建记录临时文件\n' "$PROG" "$report_dir" >&2
        return 1
    }
    if ! {
        printf '# 恢复演练记录 %s\n\n' "$(date -u +%Y-%m)"
        printf '> 由 `scripts/restore-drill.sh` 自动生成。结论只反映本次实际执行结果，未通过时不得当作演练通过。\n\n'
        printf '## 结论\n\n'
        printf '| 项目 | 值 |\n| --- | --- |\n'
        printf '| 结果 | **%s** |\n' "$overall"
        printf '| 开始 (UTC) | %s |\n' "$started_at"
        printf '| 归档 | `%s` |\n' "$archive_name"
        printf '| 归档年龄 | %s 小时（上限 %s） |\n' "${archive_age_hours:-未知}" "$max_age_hours"
        printf '| 校验和 | %s |\n' "$check_state"
        printf '| 解密 | %s |\n' "$decrypt_state"
        printf '| 归档成员审查 | %s |\n' "$members_state"
        printf '| verify | %s |\n' "$verify_state"
        printf '| restore | %s |\n' "$restore_state"
        printf '| 服务启动 / `/readyz`（响应特征核对） | %s |\n' "$serve_state"
        printf '| 数据库冒烟 | %s |\n' "$smoke_state"
        printf '| 数据库模式（server_mode） | %s |\n' "${stored_mode:-未采集}"
        printf '| 明文清理 | %s |\n' "$cleanup_state"
        printf '\n## RTO / RPO\n\n'
        printf '| 指标 | 值 | 含义 |\n| --- | --- | --- |\n'
        printf '| RTO | %s ms（%s s） | 从开跑到 `/readyz` 响应特征相符的墙钟时间 |\n' "$rto_ms" "$((rto_ms / 1000))"
        printf '| 其中 校验+解包 | %s ms | |\n' "$verify_ms"
        printf '| 其中 恢复 | %s ms | |\n' "$restore_ms"
        printf '| RPO | %s | 演练时刻与备份中最后一条消息的时间差 |\n' "${rpo_seconds:-未知}"
        printf '\n## 冒烟明细\n\n'
        printf -- '- 账号数：%s\n' "${accounts:-未采集}"
        printf -- '- 消息数：%s\n' "${messages:-未采集}"
        printf -- '- 最后一条消息时间：%s\n' "${last_message_at:-未采集}"
        printf '\n## 失败项\n\n'
        if [ "${#failures[@]}" -eq 0 ]; then
            printf '无。\n'
        else
            for failure in "${failures[@]}"; do
                printf -- '- %s\n' "$failure"
            done
        fi
        printf '\n## 局限\n\n'
        printf -- '- **本演练只验证 online 模式部署**：要求恢复库的 `server_mode` 为 `online`，并用 `--mode online` 起服务；LAN 模式备份不在本脚本覆盖范围。\n'
        printf -- '- 演练在 `--work-dir` 指定的临时目录与独立端口上进行，不触碰生产数据目录。\n'
        printf -- '- 探活核对固定响应（`/healthz`=ok、`/readyz`=ready、`text/plain`），不能证明响应来自本次服务；端口被占用或超时判失败。\n'
        printf -- '- 未提供 `--login-smoke-command` 时不做 TLS 登录冒烟，只有 `/readyz` 与数据库层校验。\n'
        printf -- '- RTO 不含人工发现故障、审批与决策时间。\n'
        printf -- '- RPO 只反映所选归档的新旧；它不能证明归档之后的消息已经丢失。\n'
    } >"$tmp" 2>"$work_dir/report.err"; then
        printf '%s: 错误: 无法写入演练记录临时文件: %s\n' "$PROG" "$tmp" >&2
        sed -n '1,5p' "$work_dir/report.err" >&2 || true
        rm -f -- "$tmp" 2>/dev/null || true
        return 1
    fi

    # 原子独占发布：目标已存在时 ln 失败，绝不覆盖。
    if ! ln -- "$tmp" "$report" 2>"$link_err"; then
        printf '%s: 错误: 无法独占创建演练记录（目标可能已存在或被并发创建，拒绝覆盖）: %s\n' \
            "$PROG" "$report" >&2
        sed -n '1,5p' "$link_err" >&2 || true
        rm -f -- "$tmp" 2>/dev/null || true
        return 1
    fi
    rm -f -- "$tmp" 2>/dev/null || true
    # 复验：报告必须是我们刚发布的普通文件（非链接），并且确实是独占新建。
    if [ -L "$report" ] || [ ! -f "$report" ]; then
        printf '%s: 错误: 演练记录发布后状态异常（不是普通文件或变成符号链接）: %s\n' "$PROG" "$report" >&2
        return 1
    fi
    return 0
}

if ! write_report; then
    printf '%s: 错误: 无法写入演练记录: %s\n' "$PROG" "$report" >&2
    exit 2
fi

info "演练记录: $report"
if [ "$overall" = "PASS" ]; then
    info "演练通过（RTO ${rto_ms}ms，RPO ${rpo_seconds:-未知}s）"
    exit 0
fi
info "演练失败：${failures[*]}"
exit 2
