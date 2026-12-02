#!/usr/bin/env bash
# Tests for restore-drill.sh (scripts/restore-drill.sh).
#
# 这些测试覆盖「证据不足/不安全却仍 PASS」的缺陷，以及「只验证 online + 故障关闭」的约束：
#   0. 开头保留 `DISABLED:` 禁用保护（第 2 行警告、第 3 行 exit 1）；
#   1. 缺 sqlite3 时必须 FAIL，而不是 skipped 后整体 PASS；
#   2. 必需查询失败（此处让 accounts 计数报错）时必须 FAIL；
#   3. 恢复库不是 online（server_mode=lan）时必须 FAIL；
#   4. 归档含 `..` 路径穿越成员在解包前就被拒绝，且退化为非零；
#   5. 归档含绝对路径成员同样被拒绝；
#   6. 归档含符号链接成员被拒绝；
#   7. 探活必须证明服务身份：端口被别的 HTTP 200 服务占用时判 FAIL；
#   8. 正向用例：全绿时才 PASS，且工作目录里的明文被清理。
#
# 脚本开头保留 `DISABLED:` 禁用保护。测试先断言这层保护还在（否则报错退出），
# 再执行去掉保护前三行的副本——这样既不改动被测文件的保护，又能验证实现逻辑。
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
subject="$here/../restore-drill.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pass=0
fail=0
ok() { pass=$((pass + 1)); printf '  ok %s\n' "$1"; }
no() { fail=$((fail + 1)); printf '  NOT OK %s\n' "$1" >&2; }

[ -f "$subject" ] || { echo "missing $subject" >&2; exit 1; }

# --- 禁用保护必须还在 -------------------------------------------------------
head1="$(sed -n '2p' "$subject")"
head3="$(sed -n '3p' "$subject")"
case "$head1" in
  *DISABLED:*) ok "keeps the DISABLED guard line" ;;
  *) no "keeps the DISABLED guard line"; exit 1 ;;
esac
case "$head3" in
  *'exit 1'*) ok "guard line exits non-zero" ;;
  *) no "guard line exits non-zero"; exit 1 ;;
esac

# 去掉保护后的可执行副本（内容与 subject 完全一致，只少前三行）。
drill="$work/drill.sh"
tail -n +4 "$subject" >"$drill"

REAL_SQLITE3="$(command -v sqlite3 || true)"

# --- 夹具：假 age / 假 backup-tool / 假服务端 -------------------------------
fake_dir="$work/fake"
mkdir -p "$fake_dir"

cat >"$fake_dir/age" <<'FAKE'
#!/usr/bin/env bash
out=""
archive=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -i) shift 2 ;;
    -d) shift ;;
    *) archive="$1"; shift ;;
  esac
done
[ -n "$out" ] && [ -n "$archive" ] || exit 1
cp -- "$archive" "$out"
FAKE

cat >"$fake_dir/backup-tool" <<'FAKE'
#!/usr/bin/env bash
command="$1"; shift
backup=""
target=""
while [ $# -gt 0 ]; do
  case "$1" in
    --backup) backup="$2"; shift 2 ;;
    --target-root) target="$2"; shift 2 ;;
    *) shift ;;
  esac
done
case "$command" in
  verify)
    [ -d "$backup" ] && [ -f "$backup/chat.db" ]
    ;;
  restore)
    mkdir -p "$target" && cp -a "$backup/." "$target/"
    ;;
  *) exit 1 ;;
esac
FAKE

# 假服务端：在 --health-listen 端口提供与真实 health.rs 一致的固定响应
# （/healthz=ok、/readyz=ready，text/plain）。这样探活的身份校验能通过，
# 测试才能集中在数据库冒烟/成员审查等真正的被测逻辑上。
cat >"$fake_dir/serve.py" <<'PY'
import sys, socketserver, http.server

host, port = sys.argv[1], int(sys.argv[2])

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?")[0].split("#")[0]
        if path == "/healthz":
            body = b"ok\n"
        elif path == "/readyz":
            body = b"ready\n"
        else:
            body = b"not found\n"
            self.send_response(404)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass

socketserver.TCPServer.allow_reuse_address = True
with socketserver.TCPServer((host, port), Handler) as server:
    server.serve_forever()
PY

cat >"$fake_dir/server" <<'FAKE'
#!/usr/bin/env bash
# 假服务端：只监听 --health-listen 端口，响应与真实 health.rs 一致。
health=""
while [ $# -gt 0 ]; do
  case "$1" in
    --health-listen) health="$2"; shift 2 ;;
    --listen|--db|--cert|--key|--mode) shift 2 ;;
    *) shift ;;
  esac
done
[ -n "$health" ] || exit 1
host="${health%:*}"
port="${health##*:}"
interp=""
for candidate in python python3 python3.11 python3.10; do
  if command -v "$candidate" >/dev/null 2>&1; then interp="$candidate"; break; fi
done
[ -n "$interp" ] || { echo "fake server needs python" >&2; exit 1; }
exec "$interp" -u "$FAKE_DIR/serve.py" "$host" "$port"
FAKE

# 「冒牌」服务：在给定端口返回 HTTP 200 但响应体不是本服务的固定文案。
# 用来证明探活确实校验了服务身份，而不是见到 200 就放行。
cat >"$fake_dir/impostor.py" <<'PY'
import sys, socketserver, http.server

host, port = sys.argv[1], int(sys.argv[2])

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"hello from somebody else\n"
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass

socketserver.TCPServer.allow_reuse_address = True
with socketserver.TCPServer((host, port), Handler) as server:
    server.serve_forever()
PY

export FAKE_DIR="$fake_dir"
chmod +x "$fake_dir/age" "$fake_dir/backup-tool" "$fake_dir/server" 2>/dev/null || true

# --- 归档夹具 ---------------------------------------------------------------
STAMP="2026-11-30T10-00-00Z"

# 在 $1 建出快照目录（含 chat.db），$2 = server_mode。
make_snapshot() {
  local src="$1" mode="$2"
  mkdir -p "$src/$STAMP/chat.db.files"
  printf 'file-payload' >"$src/$STAMP/chat.db.files/one"
  if [ -n "$REAL_SQLITE3" ]; then
    "$REAL_SQLITE3" "$src/$STAMP/chat.db" >/dev/null 2>&1 <<SQL || return 1
CREATE TABLE accounts (username TEXT NOT NULL);
CREATE TABLE chat_messages (id INTEGER PRIMARY KEY, created_at TEXT NOT NULL);
CREATE TABLE server_mode (id INTEGER PRIMARY KEY CHECK(id=1), mode TEXT NOT NULL);
INSERT INTO server_mode VALUES (1,'$mode');
INSERT INTO accounts VALUES ('alice');
INSERT INTO accounts VALUES ('bob');
INSERT INTO chat_messages VALUES (1,'2026-11-30T09:00:00Z');
SQL
  else
    # 没有 sqlite3 时用空文件占位；此时被测脚本必然判 FAIL，用例只关心失败原因。
    : >"$src/$STAMP/chat.db"
  fi
  return 0
}

make_archive() {
  local dest="$1" mode="$2"
  local src="$work/src-$mode"
  rm -rf "$src"
  make_snapshot "$src" "$mode" || return 1
  tar -cf "$dest" -C "$src" "$STAMP" || return 1
  sha256sum "$dest" >"$dest.sha256" || return 1
}

# 构造一个含恶意成员的归档：顶层仍是合法时间戳目录，但内部带穿越/链接。
make_hostile_archive() {
  local dest="$1" kind="$2"
  local src="$work/hostile-src"
  case "$kind" in
    dotdot|absolute|symlink) ;;
    *) return 1 ;;
  esac
  rm -rf "$src"
  make_snapshot "$src" online || return 1
  # 用 python 精确构造 tar，避免 GNU tar 对 `..` 的默认拒绝；这样我们测试的是
  # 被测脚本的成员审查，而不是 tar 自己的保护。
  python_bin=""
  for candidate in python python3 python3.11 python3.10; do
    if command -v "$candidate" >/dev/null 2>&1; then python_bin="$candidate"; break; fi
  done
  [ -n "$python_bin" ] || return 1
  "$python_bin" - "$src" "$dest" "$kind" "$STAMP" <<'PY' || return 1
import os, sys, tarfile

src, dest, kind, stamp = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
root = os.path.join(src, stamp)
with tarfile.open(dest, "w") as tf:
    # 合法的顶层目录与文件（先正常打包整个快照）
    tf.add(root, arcname=stamp)
    if kind == "dotdot":
        tf.add(os.path.join(root, "chat.db"), arcname=stamp + "/../escape")
    elif kind == "absolute":
        tf.add(os.path.join(root, "chat.db"), arcname="/etc/evil")
    elif kind == "symlink":
        ti = tarfile.TarInfo(stamp + "/link")
        ti.type = tarfile.SYMTYPE
        ti.linkname = "/etc/passwd"
        tf.addfile(ti)
    else:
        sys.exit(2)
PY
  sha256sum "$dest" >"$dest.sha256" || return 1
}

# 每次用例独占一个备份根 / 工作父目录，避免互相污染。
new_case() {
  local name="$1"
  dir="$work/case-$name"
  mkdir -p "$dir/backups" "$dir/work"
  printf 'AGE-SECRET-KEY-TEST\n' >"$dir/identity.txt"
}

run_drill() {
  # 用法: run_drill <case-dir> <path-override|""> [额外参数...]
  local dir="$1" path_override="$2"
  shift 2
  if [ -n "$path_override" ]; then
    PATH="$path_override" AGE_BIN="$fake_dir/age" bash "$drill" \
      --backup-tool "$fake_dir/backup-tool" \
      --server-binary "$fake_dir/server" \
      --age-identity "$dir/identity.txt" \
      --backup-root "$dir/backups" \
      --work-dir "$dir/work" \
      --report "$dir/report.md" \
      --port "$port" --health-port "$health_port" \
      --ready-timeout 30 "$@" >"$dir/stdout.log" 2>"$dir/stderr.log"
  else
    AGE_BIN="$fake_dir/age" bash "$drill" \
      --backup-tool "$fake_dir/backup-tool" \
      --server-binary "$fake_dir/server" \
      --age-identity "$dir/identity.txt" \
      --backup-root "$dir/backups" \
      --work-dir "$dir/work" \
      --report "$dir/report.md" \
      --port "$port" --health-port "$health_port" \
      --ready-timeout 30 "$@" >"$dir/stdout.log" 2>"$dir/stderr.log"
  fi
}

# 随机挑一组高位端口，降低与其它进程撞车的概率。
port=$((20000 + (RANDOM % 5000)))
health_port=$((port + 1))

report_has() {
  local dir="$1" needle="$2"
  grep -qF -- "$needle" "$dir/report.md" 2>/dev/null
}

has_python() {
  for candidate in python python3 python3.11 python3.10; do
    if command -v "$candidate" >/dev/null 2>&1; then return 0; fi
  done
  return 1
}

# 不仅要存在，还要真能签发证书：有的环境（如带上游 Miniconda 的 openssl）缺少
# openssl.cnf，二进制在但生成自签证书必然失败，此时四个起服务的用例无法给出判据。
openssl_usable=""
has_openssl() {
  if [ -z "$openssl_usable" ]; then
    if command -v openssl >/dev/null 2>&1; then
      probe_dir="$work/openssl-probe"
      mkdir -p "$probe_dir" || return 1
      if MSYS2_ARG_CONV_EXCL='/CN=' openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
          -subj "/CN=lan-chat-probe" \
          -keyout "$probe_dir/key.pem" -out "$probe_dir/cert.pem" >/dev/null 2>&1; then
        openssl_usable=1
      else
        openssl_usable=0
      fi
      rm -rf "$probe_dir"
    else
      openssl_usable=0
    fi
  fi
  [ "$openssl_usable" -eq 1 ]
}

# 构造一个不含 sqlite3 的 PATH：把当前 PATH 各目录里的可执行文件链接到临时目录，
# 跳过 sqlite3。这样「缺 sqlite3」是真实缺失，探针也不需要额外伪造。
# Windows（PATH 以 ';' 分隔）不尝试，由调用方跳过该用例。
make_minbin_without_sqlite3() {
  local dest="$1" dir tool name
  case "$PATH" in
    *';'*) return 1 ;;
  esac
  rm -rf "$dest"
  mkdir -p "$dest" || return 1
  local IFS=':'
  for dir in $PATH; do
    [ -n "$dir" ] && [ -d "$dir" ] || continue
    for tool in "$dir"/*; do
      [ -f "$tool" ] && [ -x "$tool" ] || continue
      name="${tool##*/}"
      case "$name" in sqlite3|sqlite3.exe) continue ;; esac
      [ -e "$dest/$name" ] && continue
      ln -s -- "$tool" "$dest/$name" 2>/dev/null || true
    done
  done
  [ -e "$dest/bash" ]
}

# --- 1. 全绿：必须 PASS，且明文被清理 --------------------------------------
new_case green
if ! has_openssl; then
  echo "  skip passes on a healthy online backup (openssl unavailable)" >&2
elif make_archive "$work/case-green/backups/good.tar.age" online; then
  if run_drill "$work/case-green" ""; then
    if report_has "$work/case-green" '**PASS**'; then
      ok "passes on a healthy online backup"
    else
      no "passes on a healthy online backup (report not PASS)"
    fi
    if find "$work/case-green/work" -name '*.db' -o -name 'payload.tar' 2>/dev/null | grep -q .; then
      no "scrubs plaintext after a successful drill"
    else
      ok "scrubs plaintext after a successful drill"
    fi
  else
    no "passes on a healthy online backup (exit $?)"
    sed -n '1,20p' "$work/case-green/stderr.log" >&2 || true
  fi
else
  no "passes on a healthy online backup (fixture build failed)"
fi

# --- 2. 必需查询失败：必须 FAIL --------------------------------------------
new_case sqlfail
if ! has_openssl; then
  echo "  skip fails-when-a-required-query-errors (openssl unavailable)" >&2
elif make_archive "$work/case-sqlfail/backups/good.tar.age" online; then
  shim="$work/shim-sqlfail"
  mkdir -p "$shim"
  cat >"$shim/sqlite3" <<FAKE
#!/usr/bin/env bash
shift  # -batch
db="\$1"; sql="\$2"
case "\$sql" in
  "SELECT COUNT(*) FROM accounts;")
    printf 'Error: no such table: accounts\n' >&2
    exit 1
    ;;
esac
exec "$REAL_SQLITE3" "\$db" "\$sql"
FAKE
  chmod +x "$shim/sqlite3" 2>/dev/null || true
  status=0
  run_drill "$work/case-sqlfail" "$shim:$PATH" || status=$?
  if [ "$status" -eq 2 ] && report_has "$work/case-sqlfail" '**FAILED**' \
     && report_has "$work/case-sqlfail" '必需查询失败'; then
    ok "fails when a required query errors"
  else
    no "fails when a required query errors (exit $status)"
    grep -E 'FAILED|必需查询' -n "$work/case-sqlfail/report.md" >&2 || true
  fi
else
  no "fails when a required query errors (fixture build failed)"
fi

# --- 3. 缺 sqlite3：必须 FAIL，不能 skipped 后 PASS -------------------------
if ! has_openssl; then
  echo "  skip fails-when-sqlite3-missing (openssl unavailable)" >&2
elif [ -n "$REAL_SQLITE3" ]; then
  new_case nosqlite
  if make_archive "$work/case-nosqlite/backups/good.tar.age" online; then
    minbin="$work/minbin-nosqlite"
    if ! make_minbin_without_sqlite3 "$minbin"; then
      echo "  skip fails-when-sqlite3-missing (cannot build a sqlite3-free PATH on this host)" >&2
    elif PATH="$minbin" bash -c 'command -v sqlite3 >/dev/null 2>&1'; then
      no "fails when sqlite3 is missing (probe path still has sqlite3)"
    else
      status=0
      run_drill "$work/case-nosqlite" "$fake_dir:$minbin" || status=$?
      if [ "$status" -eq 2 ] && report_has "$work/case-nosqlite" '**FAILED**' \
         && report_has "$work/case-nosqlite" '没有 sqlite3'; then
        ok "fails when sqlite3 is missing"
      else
        no "fails when sqlite3 is missing (exit $status)"
        grep -E 'FAILED|sqlite3' -n "$work/case-nosqlite/report.md" >&2 || true
        sed -n '1,15p' "$work/case-nosqlite/stderr.log" >&2 || true
      fi
    fi
  else
    no "fails when sqlite3 is missing (fixture build failed)"
  fi
else
  echo "  skip fails-when-sqlite3-missing (no sqlite3 to build the fixture)" >&2
fi

# --- 4. 非 online 库：必须 FAIL（脚本只验证 online）-------------------------
new_case lanmode
if ! has_openssl; then
  echo "  skip fails-on-a-LAN-mode-database (openssl unavailable)" >&2
elif make_archive "$work/case-lanmode/backups/good.tar.age" lan; then
  status=0
  run_drill "$work/case-lanmode" "" || status=$?
  if [ "$status" -eq 2 ] && report_has "$work/case-lanmode" '**FAILED**' \
     && report_has "$work/case-lanmode" '不是 online 模式'; then
    ok "fails on a LAN-mode database (online only)"
  else
    no "fails on a LAN-mode database (exit $status)"
    grep -E 'FAILED|online' -n "$work/case-lanmode/report.md" >&2 || true
  fi
else
  no "fails on a LAN-mode database (fixture build failed)"
fi

# --- 5. 归档成员审查：路径穿越 / 绝对路径 / 符号链接 -----------------------
run_hostile_case() {
  local kind="$1" label="$2"
  new_case "hostile-$kind"
  if has_python && make_hostile_archive "$work/case-hostile-$kind/backups/evil.tar.age" "$kind"; then
    status=0
    run_drill "$work/case-hostile-$kind" "" || status=$?
    if [ "$status" -eq 2 ] && report_has "$work/case-hostile-$kind" '**FAILED**' \
       && report_has "$work/case-hostile-$kind" '归档成员校验失败'; then
      ok "rejects $label before extraction"
    else
      no "rejects $label before extraction (exit $status)"
      grep -E 'FAILED|成员' -n "$work/case-hostile-$kind/report.md" >&2 || true
      sed -n '1,15p' "$work/case-hostile-$kind/stderr.log" >&2 || true
    fi
  else
    echo "  skip rejects-$kind (python/fixture unavailable)" >&2
  fi
}
run_hostile_case dotdot "dot-dot traversal"
run_hostile_case absolute "absolute paths"
run_hostile_case symlink "symlink members"

# --- 6. 探活必须证明服务身份：端口被冒牌服务占用时 FAIL --------------------
if has_python; then
  new_case impostor
  if make_archive "$work/case-impostor/backups/good.tar.age" online; then
    python -u "$fake_dir/impostor.py" 127.0.0.1 "$health_port" >/dev/null 2>&1 &
    impostor_pid=$!
    # 等冒牌服务真正监听上（最多 5s）。
    ready=0
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      if (exec 3<>"/dev/tcp/127.0.0.1/$health_port") 2>/dev/null; then ready=1; break; fi
      sleep 0.5
    done
    status=0
    if [ "$ready" -eq 1 ]; then
      run_drill "$work/case-impostor" "" || status=$?
    else
      status=99
    fi
    kill "$impostor_pid" 2>/dev/null || true
    wait "$impostor_pid" 2>/dev/null || true
    if [ "$status" -eq 2 ] && report_has "$work/case-impostor" '**FAILED**' \
       && report_has "$work/case-impostor" '已有进程监听'; then
      ok "refuses to accept a foreign server on the health port"
    else
      no "refuses to accept a foreign server on the health port (exit $status)"
      grep -E 'FAILED|监听|身份' -n "$work/case-impostor/report.md" >&2 || true
      sed -n '1,15p' "$work/case-impostor/stderr.log" >&2 || true
    fi
  else
    no "refuses to accept a foreign server on the health port (fixture build failed)"
  fi
else
  echo "  skip refuses-foreign-server (python unavailable)" >&2
fi

printf 'restore-drill: %s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
