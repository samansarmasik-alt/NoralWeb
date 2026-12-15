#!/bin/sh
# NoralWeb terminal istemcisi (Linux + macOS): `noral` komutunu kurar.
# Kullanim: curl -fsSL https://raw.githubusercontent.com/samansarmasik-alt/NoralWeb/main/install.sh | sh
# Test: INSTALL_DIR=/tmp/noraltest sh install.sh  (PATH degismez)
set -e
# TAG guncellendiginde asagidaki sabit SHA-256 ozetleri de ayni commit'te guncellenmelidir.
TAG="v0.37.0"
if [ "$(uname -s)" = "Darwin" ]; then
  case "$(uname -m)" in
    arm64)
      ASSET="noral-cli-macos-arm64"
      EXPECTED_SHA256="a5d134a859524dc80a1dbec79e8a6d7a59f19507636f8fb8599899e9c8b1fd1f"
      ;;
    *)
      ASSET="noral-cli-macos-x64"
      EXPECTED_SHA256="7a39e0ca71d396d2c0653199034568202354b9be8897d7433681734d3fd16b77"
      ;;
  esac
else
  ASSET="noral-cli-linux-v37"
  EXPECTED_SHA256="2c99504ddbdce0a5e471d7813685be387fb875daaeced6b8ef5e09eb99996503"
fi
URL="https://github.com/samansarmasik-alt/NoralWeb/releases/download/$TAG/$ASSET"
DIR="${INSTALL_DIR:-$HOME/.local/bin}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM HUP
TMP_FILE="$TMP_DIR/$ASSET"
echo "indiriliyor: $URL"
curl -fsSL -o "$TMP_FILE" "$URL"
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL_SHA256="$(sha256sum "$TMP_FILE" | awk '{print $1}' | tr 'A-F' 'a-f')"
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL_SHA256="$(shasum -a 256 "$TMP_FILE" | awk '{print $1}' | tr 'A-F' 'a-f')"
else
  echo "HATA: SHA-256 dogrulamasi icin sha256sum veya shasum bulunamadi." >&2
  rm -f "$TMP_FILE"
  exit 1
fi
if [ "$ACTUAL_SHA256" != "$EXPECTED_SHA256" ]; then
  echo "HATA: $ASSET SHA-256 dogrulamasi basarisiz!" >&2
  echo "  beklenen: $EXPECTED_SHA256" >&2
  echo "  bulunan : $ACTUAL_SHA256" >&2
  rm -f "$TMP_FILE"
  exit 1
fi
mkdir -p "$DIR"
mv "$TMP_FILE" "$DIR/noral"
chmod +x "$DIR/noral"
"$DIR/noral" --version
case ":$PATH:" in
  *":$DIR:"*) echo "PATH'te zaten var." ;;
  *) echo "NOT: $DIR PATH'te yok — ekle: export PATH=\"\$DIR:\$PATH\"" ;;
esac
echo 'kullanim: noral "sorgu"  |  noral --agent "soru"  |  noral --testmode'
