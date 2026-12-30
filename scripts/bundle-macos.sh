#!/bin/bash
# macOS で実行する。Apple シリコンと Intel の両方で動く yalgi.app を作り、dmg に入れる。
# 使い方: scripts/bundle-macos.sh <出力する dmg のパス>
set -euo pipefail
out=$1
cd "$(dirname "$0")/.."

# Info.plist の LSMinimumSystemVersion と揃える
export MACOSX_DEPLOYMENT_TARGET=12.0
targets=(aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
for target in "${targets[@]}"; do
  cargo build --release --locked --target "$target"
done

dir=target/macos
app=$dir/yalgi.app
rm -rf "$dir"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create target/{aarch64,x86_64}-apple-darwin/release/yalgi -output "$app/Contents/MacOS/yalgi"
cp assets/macos/icon.icns "$app/Contents/Resources/icon.icns"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sed "s/__VERSION__/$version/" assets/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# Apple シリコンでは、署名のない実行ファイルは起動できない。開発元を示さない、その場かぎりの署名を付ける
codesign --force --sign - "$app"
codesign --verify --strict "$app"

ln -s /Applications "$dir/Applications"
hdiutil create -volname yalgi -srcfolder "$dir" -format UDZO -ov "$out"
