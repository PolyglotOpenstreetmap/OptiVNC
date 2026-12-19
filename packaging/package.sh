#!/usr/bin/env bash
# Packs a release build into dist/, named as ArtCraft Launcher expects:
# optivnc-<version>-<os>-<arch>[-portable].<ext>
#
# Usage: packaging/package.sh <rust-target> <os-arch>
set -euo pipefail
cd "$(dirname "$0")/.."

target=$1
platform=$2
version=$(sed -n '/^\[package\]/,/^\[dependencies\]/s/^version = "\(.*\)"/\1/p' Cargo.toml)
build=${CARGO_TARGET_DIR:-target}/$target/release
name=optivnc-$version-$platform
id=io.github.polyglotopenstreetmap.optivnc

mkdir -p dist
out=$PWD/dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

case $platform in
  linux-*)
    root=$stage/$name
    install -Dm755 "$build/optivnc" "$root/bin/optivnc"
    install -Dm644 LICENSE "$root/share/doc/optivnc/LICENSE"
    install -d "$root/share/applications" "$root/share/icons"
    cp -R assets/icons/Linux/hicolor "$root/share/icons/"
    install -m644 packaging/optivnc.desktop "$root/share/applications/$id.desktop"
    tar -C "$stage" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
    ;;
  windows-*)
    cp "$build/optivnc.exe" LICENSE "$stage/"
    (cd "$stage" && 7z a -tzip "$(cygpath -w "$out/$name-portable.zip")" optivnc.exe LICENSE)
    ;;
  macos-*)
    app=$stage/OptiVNC.app/Contents
    mkdir -p "$app/MacOS" "$app/Resources"
    install -m755 "$build/optivnc" "$app/MacOS/optivnc"
    cp assets/icons/macOS/OptiVNC.icns LICENSE "$app/Resources/"
    sed "s/@VERSION@/$version/g; s/@ID@/$id/g" packaging/Info.plist > "$app/Info.plist"
    # Ad-hoc signature only: there is no Developer ID, so Gatekeeper still
    # warns on first launch.
    codesign --force --sign - "$stage/OptiVNC.app"
    ln -s /Applications "$stage/Applications"
    hdiutil create -volname OptiVNC -srcfolder "$stage" -ov -format UDZO "$out/$name.dmg"
    ;;
  *)
    echo "unknown platform: $platform" >&2
    exit 1
    ;;
esac
