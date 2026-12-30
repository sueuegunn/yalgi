#!/bin/bash
# macOS で実行する。yalgi.app を計測モードで開き、このリポジトリの履歴を描けるか確かめて、画面を撮る。
# 使い方: scripts/smoke-macos.sh <画面を保存する png のパス>
set -euo pipefail
shot=$1
cd "$(dirname "$0")/.."
result=$(mktemp -d)/bench.txt
target/macos/yalgi.app/Contents/MacOS/yalgi "$PWD" --bench "$result" &
app=$!
trap 'kill $app 2> /dev/null || true' EXIT
for _ in $(seq 120); do
  [ -s "$result" ] && break
  kill -0 $app || { echo "::error::yalgi が途中で終了した"; exit 1; }
  sleep 1
done
screencapture -x "$shot" || echo "::warning::画面を撮れなかった"
[ -s "$result" ] || { echo "::error::120 秒以内に描き終わらなかった"; exit 1; }
cat "$result"
