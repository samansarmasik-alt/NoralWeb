#!/bin/sh
# NoralWeb terminal istemcisi (Linux + macOS): `noral` komutunu kurar.
# Kullanim: curl -fsSL https://raw.githubusercontent.com/samansarmasik-alt/NoralWeb/main/install.sh | sh
# Test: INSTALL_DIR=/tmp/noraltest sh install.sh  (PATH degismez)
set -eu

VERSION="${NORAL_VERSION:-0.37.0}"
TAG="v${VERSION#v}"
OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin)
    case "$ARCH" in
      arm64|aarch64) ASSET="noral-cli-macos-arm64" ;;
      x86_64|amd64) ASSET="noral-cli-macos-x64" ;;
      *)
        echo "HATA: desteklenmeyen macOS mimarisi: $ARCH" >&2
        exit 1
        ;;
    esac
    ;;
  Linux)
    case "$ARCH" in
      x86_64|amd64) ASSET="noral-cli-linux-x64" ;;
      aarch64|arm64) ASSET="noral-cli-linux-arm64" ;;
      *)
        echo "HATA: desteklenmeyen Linux mimarisi: $ARCH" >&2
        exit 1
        ;;
    esac
    ;;
  *)
    echo "HATA: desteklenmeyen isletim sistemi: $OS" >&2
    exit 1
    ;;
esac

BASE_URL="${NORAL_BASE_URL:-https://github.com/samansarmasik-alt/NoralWeb/releases/download/$TAG}"
URL="$BASE_URL/$ASSET"
DIR="${INSTALL_DIR:-$HOME/.local/bin}"

TMP_DIR="$(mktemp -d)"
TMP_BIN="$TMP_DIR/$ASSET"
TMP_SUM="$TMP_DIR/SHA256SUMS"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM HUP

echo "indiriliyor: $URL"
curl -fsSL -o "$TMP_BIN" "$URL"

EXPECTED_SHA256="${NORAL_SHA256:-}"
if [ -z "$EXPECTED_SHA256" ]; then
  if curl -fsSL -o "$TMP_SUM" "$BASE_URL/SHA256SUMS" 2>/dev/null; then
    EXPECTED_SHA256="$(awk -v asset="$ASSET" '$2 == asset || $2 == "*"asset { print $1; exit }' "$TMP_SUM")"
  fi
  if [ -z "$EXPECTED_SHA256" ] && curl -fsSL -o "$TMP_SUM" "$URL.sha256" 2>/dev/null; then
    EXPECTED_SHA256="$(awk '{ print $1; exit }' "$TMP_SUM")"
  fi
fi

if [ -z "$EXPECTED_SHA256" ]; then
  echo "HATA: $ASSET icin SHA-256 dogrulama ozeti bulunamadi." >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL_SHA256="$(sha256sum "$TMP_BIN" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL_SHA256="$(shasum -a 256 "$TMP_BIN" | awk '{ print $1 }')"
else
  echo "HATA: sha256sum veya shasum bulunamadi; kurulum iptal edildi." >&2
  exit 1
fi

EXPECTED_LOWER="$(printf '%s' "$EXPECTED_SHA256" | tr '[:upper:]' '[:lower:]')"
ACTUAL_LOWER="$(printf '%s' "$ACTUAL_SHA256" | tr '[:upper:]' '[:lower:]')"
if [ "$ACTUAL_LOWER" != "$EXPECTED_LOWER" ]; then
  echo "HATA: SHA-256 uyusmazligi! beklenen=$EXPECTED_LOWER bulunan=$ACTUAL_LOWER" >&2
  exit 1
fi

mkdir -p "$DIR"
mv "$TMP_BIN" "$DIR/noral"
chmod +x "$DIR/noral"
"$DIR/noral" --version
case ":$PATH:" in
  *":$DIR:"*) echo "PATH'te zaten var." ;;
  *) echo "NOT: $DIR PATH'te yok — ekle: export PATH=\"$DIR:\$PATH\"" ;;
esac
echo 'kullanim: noral "sorgu"  |  noral --agent "soru"  |  noral --testmode'
