#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

PACKAGE_NAME="mimi-ime"
ARCH="${ARCH:-$(dpkg --print-architecture)}"

BUILD_DIR="$ROOT_DIR/build/debian"
DIST_DIR="$ROOT_DIR/dist"

VERSION="$(
    cargo metadata --no-deps --format-version 1 |
        python3 -c '
import json
import sys

data = json.load(sys.stdin)
package = next(
    (p for p in data["packages"] if p["name"] == "mimi-ime"),
    None,
)

if package is None:
    raise SystemExit("Error: mimi-ime package not found in Cargo metadata")

print(package["version"])
'
)"

PKG_DIR="$DIST_DIR/${PACKAGE_NAME}_${VERSION}_${ARCH}"
OUTPUT="$DIST_DIR/${PACKAGE_NAME}_${VERSION}_${ARCH}.deb"

echo "Building ${PACKAGE_NAME} ${VERSION} for ${ARCH}..."

# Validate input files
for file in \
    "$BUILD_DIR/package/control" \
    "$BUILD_DIR/package/mimi-ime.desktop" \
    "data/dictionaries/Viet22K.txt" \
    "images/mimi-ime-icon1.svg"
do
    if [[ ! -f "$file" ]]; then
        echo "Error: required file not found: $file" >&2
        exit 1
    fi
done

# Build binary with default Cargo features
cargo build --release --locked

# Prepare package directory
mkdir -p "$DIST_DIR"

rm -rf "$PKG_DIR"

mkdir -p \
    "$PKG_DIR/DEBIAN" \
    "$PKG_DIR/usr/lib/mimi-ime" \
    "$PKG_DIR/usr/bin" \
    "$PKG_DIR/usr/share/dictionaries" \
    "$PKG_DIR/usr/share/icons/hicolor/scalable/apps" \
    "$PKG_DIR/usr/share/applications"

# Binary
install -m755 target/release/mimi-ime \
    "$PKG_DIR/usr/lib/mimi-ime/mimi-ime"

# Dictionary
install -m644 data/dictionaries/Viet22K.txt \
    "$PKG_DIR/usr/share/dictionaries/Viet22K.txt"

# Icon
install -m644 images/mimi-ime-icon1.svg \
    "$PKG_DIR/usr/share/icons/hicolor/scalable/apps/mimi-ime.svg"

# Desktop Entry
install -m644 "$BUILD_DIR/package/mimi-ime.desktop" \
    "$PKG_DIR/usr/share/applications/mimi-ime.desktop"

# Launcher wrapper
cat > "$PKG_DIR/usr/bin/mimi-ime" <<'EOF'
#!/usr/bin/env sh

export MIMIIME_DEFAULT_VIETNAMESE_DICTIONARY="/usr/share/dictionaries/Viet22K.txt"

exec /usr/lib/mimi-ime/mimi-ime "$@"
EOF

chmod 755 "$PKG_DIR/usr/bin/mimi-ime"

# Debian metadata
sed \
    -e "s/^Version:.*/Version: ${VERSION}/" \
    -e "s/^Architecture:.*/Architecture: ${ARCH}/" \
    "$BUILD_DIR/package/control" \
    > "$PKG_DIR/DEBIAN/control"

# Build package
dpkg-deb --root-owner-group --build \
    "$PKG_DIR" \
    "$OUTPUT"

echo "Package created:"
echo "$OUTPUT"

