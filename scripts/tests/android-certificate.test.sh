#!/usr/bin/env bash
# Tests for verify-android-certificate.sh.
#
# The script is exercised with a stub `apksigner` so the test stays hermetic while still checking
# the real comparison logic: matching digests pass (colon- and case-insensitive) and any
# difference fails.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script="$here/../verify-android-certificate.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pass=0
fail=0

ok() { pass=$((pass + 1)); echo "  ok $1"; }
no() { fail=$((fail + 1)); echo "  NOT OK $1" >&2; }

digest='AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89'

# A stub apksigner that prints the digest it is told to print.
stub="$work/apksigner"
cat >"$stub" <<EOF
#!/usr/bin/env bash
cat <<'OUT'
Signer #1 certificate DN: CN=Android Debug
Signer #1 certificate SHA-256 digest: $digest
OUT
EOF
chmod +x "$stub"

apk="$work/app.apk"
: >"$apk"

# Exact match.
if bash "$script" "$apk" "$digest" "$stub" >/dev/null 2>&1; then
  ok "accepts the expected digest"
else
  no "accepts the expected digest"
fi

# Case- and separator-insensitive match.
if bash "$script" "$apk" "${digest,,}" "$stub" >/dev/null 2>&1; then
  ok "accepts a lower-case digest"
else
  no "accepts a lower-case digest"
fi
if bash "$script" "$apk" "$(tr -d ':' <<<"$digest")" "$stub" >/dev/null 2>&1; then
  ok "accepts a digest without separators"
else
  no "accepts a digest without separators"
fi

# A different certificate must fail.
if bash "$script" "$apk" "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF" "$stub" >/dev/null 2>&1; then
  no "rejects a different certificate"
else
  ok "rejects a different certificate"
fi

# A missing APK must fail.
if bash "$script" "$work/absent.apk" "$digest" "$stub" >/dev/null 2>&1; then
  no "rejects a missing APK"
else
  ok "rejects a missing APK"
fi

# An apksigner that prints nothing must fail rather than pass silently.
quiet="$work/quiet"
printf '#!/usr/bin/env bash\nexit 0\n' >"$quiet"
chmod +x "$quiet"
if bash "$script" "$apk" "$digest" "$quiet" >/dev/null 2>&1; then
  no "rejects unreadable output"
else
  ok "rejects unreadable output"
fi

echo "android-certificate: $pass passed, $fail failed"
[[ "$fail" -eq 0 ]]
