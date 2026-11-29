#!/usr/bin/env bash
# Fails unless the APK is signed by the certificate we expect.
#
# Verifying that an APK's signature is internally consistent is not enough: an attacker who
# rebuilds the app signs it with their own key, and `apksigner verify` still succeeds. Pinning the
# expected certificate SHA-256 is what actually binds the artifact to this project.
set -euo pipefail

apk="${1:?usage: verify-android-certificate.sh <apk> <expected-sha256> [apksigner]}"
expected="${2:?usage: verify-android-certificate.sh <apk> <expected-sha256> [apksigner]}"
apksigner="${3:-apksigner}"

if [[ ! -f "$apk" ]]; then
  echo "APK 不存在: $apk" >&2
  exit 1
fi

# `apksigner verify --print-certs` prints one line per signer; the release has exactly one.
# The digest is upper-case colon-separated; normalise both sides before comparing.
actual="$(
  "$apksigner" verify --print-certs "$apk" |
    awk -F'SHA-256 digest: ' '/SHA-256 digest:/ { gsub(/[[:space:]]/, "", $2); print toupper($2); exit }'
)"

if [[ -z "$actual" ]]; then
  echo "无法从 APK 读取证书 SHA-256: $apk" >&2
  exit 1
fi

normalize() { tr -d ':' <<<"$1" | tr '[:lower:]' '[:upper:]'; }
if [[ "$(normalize "$actual")" != "$(normalize "$expected")" ]]; then
  echo "APK 证书指纹不匹配" >&2
  echo "  期望: $expected" >&2
  echo "  实际: $actual" >&2
  exit 1
fi

echo "APK 证书指纹有效: $actual"
