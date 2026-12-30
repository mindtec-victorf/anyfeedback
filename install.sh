#!/bin/sh
set -eu
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) asset=anyfeedback-aarch64-apple-darwin ;;
  Darwin-x86_64) asset=anyfeedback-x86_64-apple-darwin ;;
  Linux-x86_64) asset=anyfeedback-x86_64-unknown-linux-gnu ;;
  Linux-aarch64) asset=anyfeedback-aarch64-unknown-linux-gnu ;;
  *) echo "anyfeedback: no binary for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
repo=https://github.com/mindtec-victorf/anyfeedback/releases
version=${1:-latest}
if [ "$version" = latest ]; then default="$repo/latest/download"; else default="$repo/download/$version"; fi
base=${ANYFEEDBACK_BASE:-$default}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"
want=$(awk -v a="$asset" '{ f=$2; sub(/^\*/, "", f); if (f == a) { print tolower($1); exit } }' "$tmp/SHA256SUMS")
[ -n "$want" ] || { echo "anyfeedback: SHA256SUMS has no line for $asset" >&2; exit 1; }
if command -v sha256sum >/dev/null; then got=$(sha256sum "$tmp/$asset" | cut -d' ' -f1); else got=$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1); fi
[ "$got" = "$want" ] || { echo "anyfeedback: SHA256 mismatch for $asset: expected $want, got $got" >&2; exit 1; }
key="$(dirname "$0")/app/updater.pub"
[ -f "$key" ] || { echo "anyfeedback: $key is missing" >&2; exit 1; }
if grep -q 'BEGIN PUBLIC KEY' "$key"; then
  curl -fsSL "$base/SHA256SUMS.sig" -o "$tmp/SHA256SUMS.sig" || { echo "anyfeedback: this release is not signed" >&2; exit 1; }
  openssl dgst -sha256 -verify "$key" -signature "$tmp/SHA256SUMS.sig" "$tmp/SHA256SUMS" >/dev/null || { echo "anyfeedback: the release's signature does not match" >&2; exit 1; }
else
  echo "anyfeedback: no public key in app/updater.pub, the signature is not checked" >&2
fi
mkdir -p "$HOME/.anyfeedback/bin"
chmod +x "$tmp/$asset"
mv -f "$tmp/$asset" "$HOME/.anyfeedback/bin/anyfeedback"
echo "anyfeedback installed: $HOME/.anyfeedback/bin/anyfeedback (sha256 $got)"
