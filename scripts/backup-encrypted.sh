#!/usr/bin/env bash
printf '%s\n' 'DISABLED: encrypted backup has unresolved retention and security defects; do not use.' >&2
exit 1
# 加密备份：在一次运行里完成 快照 -> 自检 -> age 加密 -> 校验和 -> 保留策略 -> （可选）异地投递。
#
# 设计约束（与 docs/operations.md §4 一致）：
#   * 备份内容含 TLS 私钥与 device-secret，因此**默认必须加密**；`--allow-plaintext`
#     是显式逃生口，只用于本机验证或没有 age 的临时环境，且会在输出和状态文件里留痕。
#     明文归档**禁止**异地投递：`--allow-plaintext` 与 `--remote-command` 互斥，
#     参数解析后与真正投递前各校验一次（纵深防御）。
#   * 归档与校验和先写到备份根内的独占临时文件（mktemp），校验通过后才用硬链接
#     原子发布到最终名：硬链接在目标已存在时原子失败（EEXIST），因此既不会覆盖
#     旧归档，也不会让读者看到写了一半的文件。文件系统不支持硬链接时**拒绝发布**
#     （故障关闭），绝不退化成非原子的 rename/copy。
#   * 任何失败路径都会删掉未发布的临时归档、临时校验和与明文暂存目录，不留半成品、
#     不留明文。清理本身失败时退出码非 0（2），不算成功。
#   * 保留策略只轮转「本脚本时间戳格式 + 与本次运行同类型 + 校验和文件存在、
#     只引用该归档本身且校验通过」的归档；没有校验和、格式异常或校验不通过的
#     归档一律保留并告警，避免删掉唯一副本。本次刚发布的归档永不参与删除。
#   * 异地投递只接受一个可执行文件路径 + 两个位置参数（归档、校验和文件），
#     不做 shell 求值，避免把配置变成命令注入面；可执行性在备份开始前就检查。
#   * 锁语义故障关闭：`mkdir` 原子创建；锁被占用或锁状态不明时报错退出，绝不并发
#     进入，也不自动接管「疑似失效」的锁（pid 复用会让 kill -0 误判），确认没有
#     备份在运行后手动删除锁目录。
#
# 退出码：
#   0 成功
#   1 用法/参数/环境错误（含锁被占用、明文+远程冲突、异地程序不可执行）
#   2 备份、校验、发布或清理失败
#   3 异地投递失败（本地归档仍然有效，--ignore-remote-failure 时降为警告）
set -euo pipefail
umask 077

PROG=${0##*/}

die() { printf '%s: 错误: %s\n' "$PROG" "$*" >&2; exit 1; }
fail_backup() { printf '%s: 错误: %s\n' "$PROG" "$*" >&2; exit 2; }
warn() { printf '%s: 警告: %s\n' "$PROG" "$*" >&2; }
info() { printf '%s: %s\n' "$PROG" "$*"; }

# 判断一个「已存在的」状态路径是否不安全、必须拒绝覆盖。
# 安全 = 普通文件、不是符号链接，且它的所有硬链接别名都只能是本脚本自己的
# `.state-*` 临时文件（额外链接数必须恰好等于这些别名数）。这样即便归档被硬链接
# 成状态文件名字，也不会被就地改写。
# 返回 0 表示不安全（调用方应拒绝），1 表示安全。路径不存在时返回 1（无需拒绝）。
state_path_unsafe() {
    local path="$1" dir="$2" links temps
    if [ -L "$path" ]; then return 0; fi
    if [ ! -e "$path" ]; then return 1; fi
    if [ ! -f "$path" ]; then return 0; fi
    links="$(stat -c %h -- "$path" 2>/dev/null || printf '1')"
    case "$links" in ''|*[!0-9]*) return 0 ;; esac
    [ "$links" -gt 1 ] || return 1
    temps="$(find "$dir" -maxdepth 1 -type f -name '.state-*' -samefile "$path" -print 2>/dev/null \
        | wc -l | tr -d ' ')"
    case "$temps" in ''|*[!0-9]*) return 0 ;; esac
    [ "$((links - 1))" -eq "$temps" ] || return 0
    return 1
}


usage() {
    cat <<'EOF'
用法: backup-encrypted.sh --host-dir DIR --backup-root DIR --backup-tool PATH
                          --age-recipient KEY [选项]

必填:
  --host-dir DIR          主机数据目录（含 chat.db、certs/、device-secret）
  --backup-root DIR       加密归档的存放根目录（与 host-dir 不能互相包含）
  --backup-tool PATH      lan-chat-backup 可执行文件
  --age-recipient KEY     age 公钥（age1...）或 recipients 文件路径（文件走 age -R）

选项:
  --keep N                保留最近 N 份加密归档（默认 30，最小 1）
  --bot-key-file PATH     可选，随备份一起封存
  --remote-command PATH   可选，异地投递程序；以 PATH <归档> <校验和文件> 调用
                          （与 --allow-plaintext 互斥：明文归档禁止离开本机）
  --ignore-remote-failure 异地投递失败只警告，仍返回 0
  --allow-plaintext       不做 age 加密（仅本机验证；会在状态文件记录 encrypted=false）
  --min-free-bytes N      备份根所在分区的最小可用空间（默认 2 GiB），不足即中止
  --state-file PATH       运行状态 JSON 的写入位置（默认 <backup-root>/last-backup.json）
  --dry-run               只做前置检查并打印计划，不备份
  -h, --help              显示本帮助

环境变量: 同名长选项可用 CHAT_BACKUP_* 形式提供，例如 CHAT_BACKUP_KEEP=14。
EOF
}

host_dir=""
backup_root=""
backup_tool=""
age_recipient=""
keep="${CHAT_BACKUP_KEEP:-30}"
bot_key=""
remote_command=""
ignore_remote_failure=0
allow_plaintext=0
min_free_bytes="${CHAT_BACKUP_MIN_FREE_BYTES:-$((2 * 1024 * 1024 * 1024))}"
state_file=""
state_file_set=0
dry_run=0

while [ $# -gt 0 ]; do
    case "$1" in
        --host-dir) host_dir="${2-}"; shift 2 ;;
        --backup-root) backup_root="${2-}"; shift 2 ;;
        --backup-tool) backup_tool="${2-}"; shift 2 ;;
        --age-recipient) age_recipient="${2-}"; shift 2 ;;
        --keep) keep="${2-}"; shift 2 ;;
        --bot-key-file) bot_key="${2-}"; shift 2 ;;
        --remote-command) remote_command="${2-}"; shift 2 ;;
        --ignore-remote-failure) ignore_remote_failure=1; shift ;;
        --allow-plaintext) allow_plaintext=1; shift ;;
        --min-free-bytes) min_free_bytes="${2-}"; shift 2 ;;
        --state-file) state_file="${2-}"; state_file_set=1; shift 2 ;;
        --dry-run) dry_run=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "未知参数: $1（--help 查看用法）" ;;
    esac
done

[ -n "$host_dir" ] || die "缺少 --host-dir"
[ -n "$backup_root" ] || die "缺少 --backup-root"
[ -n "$backup_tool" ] || die "缺少 --backup-tool"
case "$keep" in
    ''|*[!0-9]*) die "--keep 必须是正整数: $keep" ;;
esac
[ "$keep" -ge 1 ] || die "--keep 必须 >= 1，否则会删掉刚做的备份"
case "$min_free_bytes" in
    ''|*[!0-9]*) die "--min-free-bytes 必须是非负整数" ;;
esac

# 明文归档里有 TLS 私钥与 device-secret，任何形式的离机投递都不允许。
if [ "$allow_plaintext" -eq 1 ] && [ -n "$remote_command" ]; then
    die "--allow-plaintext 与 --remote-command 不能同时使用：明文归档含私钥，禁止离开本机"
fi

# ---- 前置检查：路径 -------------------------------------------------------
[ -d "$host_dir" ] || die "主机数据目录不存在: $host_dir"
[ -f "$host_dir/chat.db" ] || die "主机数据目录缺少 chat.db: $host_dir"
[ -x "$backup_tool" ] || [ -f "$backup_tool" ] || die "备份工具不存在: $backup_tool"

host_real="$(cd "$host_dir" && pwd -P)"
mkdir -p "$backup_root"
root_real="$(cd "$backup_root" && pwd -P)"

case "$root_real/" in
    "$host_real"/*) die "备份根目录不能位于主机数据目录内: $root_real" ;;
esac
case "$host_real/" in
    "$root_real"/*) die "主机数据目录不能位于备份根目录内: $host_real" ;;
esac

# ---- 前置检查：状态文件路径 ----------------------------------------------
# --state-file 允许多种写法；这里归一到「必须存在且是目录的父目录」+「一个不会
# 与任何受保护对象重叠的最终文件名」。
#
# 受保护对象（任一重叠都会造成数据丢失，一律拒绝）：
#   * 主机数据目录本身及其内部任何内容（例：--state-file <host>/chat.db 会把
#     数据库整文件改写成 JSON）。
#   * 备份根本身及内部「会被本脚本使用」的名字：本次快照/归档/校验和、锁目录、
#     明文暂存目录、临时文件前缀。用通配判断，覆盖本次与其它运行的同类名字。
#   * 现有状态的「安全写入」还会再查一次 inode/类型（见 write_state），防止
#     符号链接或硬链接把写入重定向到归档。
state_target=""
state_dir_real=""
state_base=""
if [ -n "$state_file" ]; then
    state_base="${state_file##*/}"
    case "$state_file" in
        */) die "--state-file 必须指向文件而不是目录（以 / 结尾）: $state_file" ;;
    esac
    [ -n "$state_base" ] || die "--state-file 缺少文件名: $state_file"
    state_dir_arg="$(dirname -- "$state_file")"
    [ -d "$state_dir_arg" ] || die "--state-file 的父目录不存在（请先创建，脚本不会隐式建目录以外的东西）: $state_dir_arg"

    # 父目录物理路径；同时拒绝父目录为符号链接（否则 realpath 与写入路径不一致，
    # 后续所有重叠检查都会被绕过）。
    if [ -L "$state_dir_arg" ]; then
        die "--state-file 的父目录是符号链接，拒绝写入（防止重定向）: $state_dir_arg"
    fi
    state_dir_real="$(cd "$state_dir_arg" && pwd -P)" \
        || die "无法解析 --state-file 的父目录: $state_dir_arg"
    # recycle-bin / 挂载点等都不必特判，但必须确保解析前后父目录仍是同一物理目录，
    # 防止解析期间被替换成符号链接。
    if [ ! -d "$state_dir_real" ] || [ -L "$state_dir_real" ]; then
        die "--state-file 的父目录不安全: $state_dir_real"
    fi

    # 拒绝以 '-' 开头的文件名：避免被误当作选项（纵深防御，这里其实不会被当选项）。
    case "$state_base" in
        -*) die "--state-file 文件名不能以 '-' 开头: $state_base" ;;
        .|..) die "--state-file 文件名非法: $state_base" ;;
    esac

    state_target="$state_dir_real/$state_base"

    # (a) 与主机数据目录重叠：状态文件不得落在 host_dir 内，也不得就是 host_dir。
    case "$state_target/" in
        "$host_real"/*) die "--state-file 不能位于主机数据目录内（会覆盖源数据）: $state_target" ;;
    esac
    [ "$state_target" = "$host_real" ] && die "--state-file 不能就是主机数据目录: $state_target"

    # (b) 与备份根内部受保护名字重叠。只要落在备份根内，名字就必须是「不会被本
    #     脚本当作快照/归档/校验和/锁/暂存/临时文件」的名字；唯一白名单是默认的
    #     last-backup.json。用通配而非精确匹配，覆盖本次以及其它运行产生的同类名字。
    case "$state_target/" in
        "$root_real"/*)
            if [ "$state_base" != "last-backup.json" ]; then
                case "$state_base" in
                    .backup.lock|.staging-*|.publish-*)
                        die "--state-file 名与锁目录/明文暂存/临时文件前缀重叠，拒绝: $state_target" ;;
                    *.tar.gz|*.tar.age|*.sha256|*.tar|*.tgz)
                        die "--state-file 名与归档/校验和重叠，拒绝: $state_target" ;;
                    [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]-[0-9][0-9]-[0-9][0-9]Z*)
                        die "--state-file 名与本脚本的快照时间戳格式重叠，拒绝: $state_target" ;;
                esac
            fi
            # 备份根内不允许三级以上嵌套的状态文件（防止把状态写进归档的伴生目录
            # 或将来新增的元数据目录）；只允许 root/last-backup.json 或 root/<目录>/<文件>。
            rel="${state_target#"$root_real"/}"
            case "$rel" in
                */*/*) die "--state-file 在备份根内嵌套过深，拒绝: $state_target" ;;
            esac
            ;;
    esac

    # (c) 现有路径安全审查：已存在的状态文件必须是普通文件（非符号链接、非目录、
    #     非设备等），且不能与任何归档/校验和是同一 inode（硬链接别名），也不能有
    #     可疑的多重硬链接。命中即拒绝，绝不在其上覆盖写。
    if state_path_unsafe "$state_target" "$state_dir_real"; then
        die "--state-file 已存在且不安全（符号链接/非普通文件/多重硬链接/归档别名），拒绝覆盖: $state_target"
    fi
    if [ -e "$state_target" ] && find "$root_real" -maxdepth 1 -type f \
         \( -name '*.tar.gz' -o -name '*.sha256' -o -name '*.tar.age' \) \
         -samefile "$state_target" -print -quit 2>/dev/null | grep -q .; then
        die "--state-file 与备份归档/校验和是同一文件（硬链接），拒绝覆盖: $state_target"
    fi
fi

# 备份根不能对组/其他可读：里面将来是私钥的密封副本。
if [ -n "$(find "$root_real" -maxdepth 0 -perm /077 2>/dev/null)" ]; then
    warn "备份根目录权限过宽（建议 0700）: $root_real"
fi

# ---- 前置检查：加密能力 ---------------------------------------------------
age_recipient_file=0
recipients_path=""
if [ "$allow_plaintext" -eq 1 ]; then
    warn "--allow-plaintext 已启用：归档里将包含 TLS 私钥与 device-secret 的明文。"
    warn "仅用于本机验证；生产环境必须使用 age 加密。"
else
    [ -n "$age_recipient" ] || die "缺少 --age-recipient（或用 --allow-plaintext 显式承担风险）"
    command -v age >/dev/null 2>&1 || die "找不到 age 命令；请安装 age 或使用 --allow-plaintext 做本机验证"
    if [ -f "$age_recipient" ]; then
        [ -s "$age_recipient" ] || die "age recipients 文件为空: $age_recipient"
        [ -r "$age_recipient" ] || die "age recipients 文件不可读: $age_recipient"
        # 归一成绝对路径：后面不 cd，但仍避免以 '-' 开头的路径被当成 age 选项。
        recipients_path="$(cd "$(dirname -- "$age_recipient")" && pwd -P)/${age_recipient##*/}"
        age_recipient_file=1
    else
        case "$age_recipient" in
            age1*) : ;;
            *) die "--age-recipient 既不是存在的文件，也不是 age1... 形式的公钥: $age_recipient" ;;
        esac
    fi
fi

# ---- 前置检查：异地投递程序 -----------------------------------------------
# 提前检查，避免先做完备份再因为配置错误失败。
if [ -n "$remote_command" ]; then
    [ -f "$remote_command" ] || die "异地投递程序不存在: $remote_command"
    [ -x "$remote_command" ] || die "异地投递程序不可执行: $remote_command"
fi

# ---- 前置检查：磁盘余量 ---------------------------------------------------
free_kb=""
if free_kb="$(df -Pk "$root_real" 2>/dev/null | awk 'NR==2 {print $4}')" && [ -n "$free_kb" ]; then
    free_bytes=$((free_kb * 1024))
    if [ "$free_bytes" -lt "$min_free_bytes" ]; then
        die "备份根所在分区可用 ${free_bytes} 字节，低于下限 ${min_free_bytes}；先清理再备份"
    fi
    info "可用空间 ${free_bytes} 字节（下限 ${min_free_bytes}）"
else
    warn "无法读取 df 结果，跳过磁盘余量检查"
fi

if [ "$dry_run" -eq 1 ]; then
    info "dry-run：将备份 $host_real -> $root_real（加密=$([ "$allow_plaintext" -eq 1 ] && echo no || echo age)）"
    exit 0
fi

# ---- 清理与锁 -------------------------------------------------------------
lock_dir="$root_real/.backup.lock"
lock_owned=0
staging=""
archive_tmp=""
sha_tmp=""

cleanup() {
    local status=$?
    local failed=0
    local owner=""

    if [ -n "$archive_tmp" ] && [ -e "$archive_tmp" ]; then
        if ! rm -f -- "$archive_tmp"; then
            printf '%s: 错误: 无法删除未发布的临时归档: %s\n' "$PROG" "$archive_tmp" >&2
            failed=1
        fi
    fi
    archive_tmp=""

    if [ -n "$sha_tmp" ] && [ -e "$sha_tmp" ]; then
        if ! rm -f -- "$sha_tmp"; then
            printf '%s: 错误: 无法删除未发布的临时校验和文件: %s\n' "$PROG" "$sha_tmp" >&2
            failed=1
        fi
    fi
    sha_tmp=""

    if [ -n "$staging" ] && [ -d "$staging" ]; then
        # 明文暂存里含私钥，必须无条件清掉；删不掉就不能报成功。
        if ! rm -rf -- "$staging"; then
            printf '%s: 错误: 无法删除明文暂存目录（含私钥），请手动清理: %s\n' "$PROG" "$staging" >&2
            failed=1
        fi
    fi
    staging=""

    if [ "$lock_owned" -eq 1 ]; then
        owner="$(cat "$lock_dir/pid" 2>/dev/null || true)"
        # 锁是我们自己 mkdir 出来的；pid 文件缺失（自己写失败）或内容是自己时都要释放，
        # 否则每次失败都留下一个「状态不明」的锁，让后续运行全部故障关闭。
        if [ -z "$owner" ] || [ "$owner" = "$$" ]; then
            if ! rm -rf -- "$lock_dir"; then
                printf '%s: 错误: 无法释放备份锁，请手动清理: %s\n' "$PROG" "$lock_dir" >&2
                failed=1
            fi
        else
            printf '%s: 警告: 备份锁已不属于本进程（pid %s），保留不删除\n' "$PROG" "$owner" >&2
        fi
        lock_owned=0
    fi

    if [ "$failed" -eq 1 ] && [ "$status" -eq 0 ]; then
        status=2
    fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# 锁竞争一律故障关闭：拿不到锁就退出，绝不与另一个备份并发写同一个备份根，
# 也不自动接管「疑似失效」的锁（pid 复用会让 kill -0 误判为存活/死亡）。
if mkdir "$lock_dir" 2>/dev/null; then
    lock_owned=1
else
    held_pid="$(cat "$lock_dir/pid" 2>/dev/null || true)"
    case "$held_pid" in
        '') die "备份锁存在但读不到 pid（状态不明，可能另一个备份正在启动）；确认没有备份在运行后手动删除: $lock_dir" ;;
        *[!0-9]*) die "备份锁 pid 非法（$held_pid）；确认后手动删除: $lock_dir" ;;
    esac
    if kill -0 "$held_pid" 2>/dev/null; then
        die "另一个备份进程正在运行（pid $held_pid）"
    fi
    die "备份锁可能已失效（pid $held_pid）；确认没有备份运行后手动删除: $lock_dir"
fi
# 独占写 pid：避免与另一个进程交错。写失败就释放锁并退出（故障关闭）。
if ! ( set -o noclobber; printf '%s\n' "$$" >"$lock_dir/pid" ) 2>/dev/null; then
    die "无法独占写入备份锁 pid 文件: $lock_dir/pid"
fi

# ---- 1. 快照 + 自检 -------------------------------------------------------
staging="$(mktemp -d "$root_real/.staging-XXXXXX")" || fail_backup "无法创建明文暂存目录"
info "快照到明文暂存区（运行结束后删除）: $staging"

tool_args=(backup --db "$host_real" --out "$staging")
[ -n "$bot_key" ] && tool_args+=(--bot-key-file "$bot_key")
"$backup_tool" "${tool_args[@]}" >&2 || fail_backup "lan-chat-backup backup 失败"

snapshot=""
for candidate in "$staging"/*; do
    [ -d "$candidate" ] || continue
    case "${candidate##*/}" in
        [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]-[0-9][0-9]-[0-9][0-9]Z) snapshot="$candidate" ;;
    esac
done
[ -n "$snapshot" ] || fail_backup "备份工具没有产出时间戳目录: $staging"
stamp="${snapshot##*/}"
info "快照: $stamp"

"$backup_tool" verify --backup "$snapshot" >&2 || fail_backup "快照自检失败: $stamp"

# ---- 2. 打包/加密到独占临时文件（不直接写最终名） --------------------------
if [ "$allow_plaintext" -eq 1 ]; then
    archive_name="$stamp.tar.gz"
else
    archive_name="$stamp.tar.age"
fi
archive="$root_real/$archive_name"

# mktemp 以 O_EXCL 创建：名字碰撞或并发尝试都不会复用别人的文件。
archive_tmp="$(mktemp "$root_real/.publish-$stamp-XXXXXX")" || fail_backup "无法创建临时归档文件"
sha_tmp="$(mktemp "$root_real/.publish-sha-$stamp-XXXXXX")" || fail_backup "无法创建临时校验和文件"

if [ "$allow_plaintext" -eq 1 ]; then
    tar -czf "$archive_tmp" -C "$staging" "$stamp" || fail_backup "打包失败"
else
    age_args=(-o "$archive_tmp")
    if [ "$age_recipient_file" -eq 1 ]; then
        age_args+=(-R "$recipients_path")
    else
        age_args+=(-r "$age_recipient")
    fi
    tar -cf - -C "$staging" "$stamp" | age "${age_args[@]}" || fail_backup "age 加密失败"
fi
[ -s "$archive_tmp" ] || fail_backup "归档为空: $archive_tmp"

digest="$(sha256sum -- "$archive_tmp" | awk '{print $1}')"
[ -n "$digest" ] || fail_backup "无法计算归档校验和"
archive_bytes="$(wc -c <"$archive_tmp" | tr -d ' ')"
printf '%s *%s\n' "$digest" "$archive_name" >"$sha_tmp" || fail_backup "无法写入临时校验和文件"

# 原子发布：同目录硬链接。目标已存在时 ln 原子失败（EEXIST），因此不会覆盖旧归档；
# 硬链接指向已写满的 inode，读者看不到半成品。
publish_no_clobber() {
    local src="$1" dst="$2"
    if [ -e "$dst" ] || [ -L "$dst" ]; then
        return 1
    fi
    if ln -- "$src" "$dst" 2>/dev/null; then
        rm -f -- "$src" || true
        return 0
    fi
    return 1
}

if ! publish_no_clobber "$archive_tmp" "$archive"; then
    if [ -e "$archive" ] || [ -L "$archive" ]; then
        fail_backup "目标归档已存在，拒绝覆盖（确认后手动清理）: $archive"
    fi
    fail_backup "无法原子发布归档（文件系统可能不支持硬链接，拒绝非原子写入）: $archive"
fi
archive_tmp=""
if ! publish_no_clobber "$sha_tmp" "$archive.sha256"; then
    fail_backup "无法发布校验和文件: $archive.sha256（归档已落盘，但不会被轮转）"
fi
sha_tmp=""
info "归档: $archive（${archive_bytes} 字节，sha256 ${digest}）"

# ---- 3. 删除明文暂存 ------------------------------------------------------
# 删不掉明文（含私钥）就是失败：不能带着残留明文报成功。
if ! rm -rf -- "$staging"; then
    fail_backup "无法删除明文暂存目录（含私钥），请手动清理: $staging"
fi
staging=""

# ---- 4. 保留策略 ----------------------------------------------------------
# 只轮转同时满足以下条件的归档：名字严格符合本脚本时间戳格式、与本次运行同类型、
# 校验和文件存在且只引用该归档本身、校验通过。其余一律保留（宁可不删，也不删掉
# 唯一副本）。本次刚发布的归档永不参与删除。
if [ "$allow_plaintext" -eq 1 ]; then
    prune_ext=".tar.gz"
else
    prune_ext=".tar.age"
fi

candidates=()
while IFS= read -r candidate; do
    [ -n "$candidate" ] || continue
    candidates+=("$candidate")
done < <(
    find "$root_real" -maxdepth 1 -type f -name "*$prune_ext" -print 2>/dev/null \
        | while IFS= read -r candidate; do
            base="${candidate##*/}"
            stem="${base%"$prune_ext"}"
            case "$stem" in
                [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]-[0-9][0-9]-[0-9][0-9]Z) printf '%s\n' "$candidate" ;;
            esac
        done | LC_ALL=C sort
)

verified_list=()
for candidate in "${candidates[@]}"; do
    [ "$candidate" = "$archive" ] && continue
    base="${candidate##*/}"
    if [ ! -f "$candidate.sha256" ]; then
        warn "跳过没有校验和的归档（不轮转）: $base"
        continue
    fi
    # 校验和文件必须恰好一行、摘要 64 位十六进制、且引用归档本身；
    # 否则可能用别的文件的摘要「认证」这个归档。
    sha_lines="$(awk 'END {print NR}' "$candidate.sha256" 2>/dev/null || printf '0')"
    if [ "$sha_lines" != "1" ]; then
        warn "跳过校验和格式异常（行数 $sha_lines，不轮转）: $base"
        continue
    fi
    sha_sum=""
    sha_name=""
    IFS=$' \t' read -r sha_sum sha_name _ <"$candidate.sha256" || true
    sha_name="${sha_name#\*}"
    case "$sha_sum" in
        *[!0-9a-fA-F]*) warn "跳过校验和摘要非法（不轮转）: $base"; continue ;;
    esac
    [ "${#sha_sum}" -eq 64 ] || { warn "跳过校验和摘要长度异常（不轮转）: $base"; continue; }
    if [ "$sha_name" != "$base" ]; then
        warn "跳过校验和指向其它文件的归档（不轮转）: $base"
        continue
    fi
    if ( cd "$root_real" && sha256sum -c --status -- "$base.sha256" ); then
        verified_list+=("$candidate")
    else
        warn "跳过校验和不匹配或不完整的归档（不轮转）: $base"
    fi
done

if [ "${#verified_list[@]}" -gt "$keep" ]; then
    remove_count=$(( ${#verified_list[@]} - keep ))
    idx=0
    while [ "$idx" -lt "$remove_count" ]; do
        old="${verified_list[$idx]}"
        idx=$((idx + 1))
        if ! rm -f -- "$old" "$old.sha256"; then
            fail_backup "无法删除旧归档: ${old##*/}"
        fi
        info "已删除旧归档: ${old##*/}"
    done
fi

# ---- 5. 状态写入（先定义，异地投递失败路径要用） --------------------------
write_state() {
    local status="$1"
    local target="${state_file:-$root_real/last-backup.json}"
    local target_dir tmp
    local encrypted="true"
    [ "$allow_plaintext" -eq 1 ] && encrypted="false"

    target_dir="$(dirname -- "$target")"
    # 父目录必须已存在且是目录：不自作主张 mkdir -p，避免把状态写进意外位置
    # （比如拼错的 --state-file 把某路径变成目录树）。
    if [ ! -d "$target_dir" ] || [ -L "$target_dir" ]; then
        warn "状态文件父目录不存在或不安全: $target_dir"
        return 1
    fi

    # 临时文件必须与最终文件同目录，且用 mktemp 独占创建；前缀刻意不与归档/快照/
    # 校验和撞名。放在 final 同目录保证 rename 原子。
    tmp="$(mktemp "$target_dir/.state-$stamp-XXXXXX" 2>/dev/null)" \
        || { warn "无法创建状态文件临时文件: $target_dir"; return 1; }
    if ! ( umask 077; cat >"$tmp" <<EOF
{
  "schema": 1,
  "created_at": "$(date -u +%Y-%m-%dT%H:%M:%SZ)",
  "snapshot": "$stamp",
  "archive": "${archive##*/}",
  "sha256": "$digest",
  "bytes": $archive_bytes,
  "encrypted": $encrypted,
  "keep": $keep,
  "remote_status": "$status"
}
EOF
    ); then
        rm -f -- "$tmp"
        warn "无法写入状态文件临时文件: $tmp"
        return 1
    fi

    # 发布前对「目标」再做一次现场校验（TOCTOU 纵深防御）：目标要么不存在，要么
    # 是普通单链接文件（或仅有本脚本临时文件作为额外别名），且不与任何归档/校验和
    # 共 inode。命中不安全状态就放弃，保留旧状态文件不动，绝不覆盖。
    if state_path_unsafe "$target" "$target_dir"; then
        rm -f -- "$tmp"
        warn "状态文件在写入期间变得不安全（符号链接/非常规文件/多重硬链接），拒绝覆盖: $target"
        return 1
    fi
    if [ -e "$target" ] && find "$root_real" -maxdepth 1 -type f \
         \( -name '*.tar.gz' -o -name '*.sha256' -o -name '*.tar.age' \) \
         -samefile "$target" -print -quit 2>/dev/null | grep -q .; then
        rm -f -- "$tmp"
        warn "状态文件与归档/校验和是同一文件（硬链接），拒绝覆盖: $target"
        return 1
    fi

    # 发布：
    #   * 目标不存在 —— 用 ln 硬链接独占创建；若被并发创建则 ln 失败，绝不覆盖。
    #   * 目标已存在 —— 它已通过上面的安全检查，用 mv -f 原位替换。mv 只改目录项，
    #     永远不会把字节写进别的 inode；即便目标在检查后被换成归档硬链接，也只会
    #     减少归档的链接计数，不会破坏归档内容。绝不 open(O_TRUNC) 目标。
    if [ -e "$target" ] || [ -L "$target" ]; then
        if ! mv -f -- "$tmp" "$target"; then
            rm -f -- "$tmp"
            warn "无法原子发布状态文件: $target"
            return 1
        fi
    elif ! ln -- "$tmp" "$target" 2>/dev/null; then
        rm -f -- "$tmp"
        warn "状态文件目标已存在或无法独占创建，拒绝覆盖: $target"
        return 1
    else
        rm -f -- "$tmp"
    fi
    info "状态已写入: $target"
}

# ---- 6. 异地投递 ----------------------------------------------------------
remote_status="skipped"
if [ -n "$remote_command" ]; then
    # 纵深防御：即便参数校验被绕过，也绝不允许明文归档离机。
    if [ "$allow_plaintext" -eq 1 ]; then
        fail_backup "拒绝异地投递明文归档（含私钥）: $remote_command"
    fi
    if "$remote_command" "$archive" "$archive.sha256"; then
        remote_status="ok"
        info "异地投递完成: $remote_command"
    else
        remote_status="failed"
        if [ "$ignore_remote_failure" -eq 1 ]; then
            warn "异地投递失败（本地归档有效）: $remote_command"
        else
            write_state "$remote_status" || warn "异地投递失败后状态文件也未能写入"
            printf '%s: 错误: 异地投递失败（本地归档有效，可用 --ignore-remote-failure 降级）\n' "$PROG" >&2
            exit 3
        fi
    fi
fi

# ---- 7. 状态文件 ----------------------------------------------------------
write_state "$remote_status" || fail_backup "状态文件写入失败: ${state_file:-$root_real/last-backup.json}"

info "备份成功: ${archive##*/}"
