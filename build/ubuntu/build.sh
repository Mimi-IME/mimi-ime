
#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

PACKAGE_NAME="mimi-ime"
ARCH="${ARCH:-amd64}"

VERSION="$(cargo metadata --no-deps --format-version 1 | \
    python3 -c '
import json, sys
data = json.load(sys.stdin)
print(next(p["version"] for p in data["packages"] if p["name"] == "mimi-ime"))
')"

BUILD_DIR="$ROOT_DIR/build/ubuntu"
DIST_DIR="$ROOT_DIR/dist"
PKG_DIR="$DIST_DIR/${PACKAGE_NAME}_${VERSION}_${ARCH}"

echo "Building ${PACKAGE_NAME} ${VERSION}..."

cargo build --release --locked \
    --no-default-features \
    --features notifications,text-suggestion

rm -rf "$PKG_DIR"
mkdir -p \
    "$PKG_DIR/DEBIAN" \
    "$PKG_DIR/usr/lib/mimi-ime" \
    "$PKG_DIR/usr/bin" \
    "$PKG_DIR/usr/share/dictionaries" \
    "$PKG_DIR/usr/share/icons/hicolor/scalable/apps"

# Binary
install -m755 target/release/mimi-ime \
    "$PKG_DIR/usr/lib/mimi-ime/mimi-ime"

# Dictionary
install -m644 data/dictionaries/Viet22K.txt \
    "$PKG_DIR/usr/share/dictionaries/Viet22K.txt"

# Icon
install -m644 images/mimi-ime-icon1.svg \
    "$PKG_DIR/usr/share/icons/hicolor/scalable/apps/mimi-ime.svg"

# Launcher wrapper
cat > "$PKG_DIR/usr/bin/mimi-ime" <<'EOF'
#!/usr/bin/env sh

export MIMIIME_DEFAULT_VIETNAMESE_DICTIONARY="/usr/share/dictionaries/Viet22K.txt"

exec /usr/lib/mimi-ime/mimi-ime "$@"
EOF

chmod 755 "$PKG_DIR/usr/bin/mimi-ime"

# Debian metadata
sed "s/^Version:.*/Version: ${VERSION}/" \
    "$BUILD_DIR/package/control" > "$PKG_DIR/DEBIAN/control"

# Build package
mkdir -p "$DIST_DIR"

dpkg-deb --root-owner-group --build \
    "$PKG_DIR" \
    "$DIST_DIR/${PACKAGE_NAME}_${VERSION}_${ARCH}.deb"

echo "Package created:"
echo "$DIST_DIR/${PACKAGE_NAME}_${VERSION}_${ARCH}.deb"

