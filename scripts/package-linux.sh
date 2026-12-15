#!/usr/bin/env bash
# 构建 Linux 发行包：先构建 Rust 守护进程，再构建 Flutter 界面，
# 最后把 meshd 放进 Flutter bundle，让界面可以自动找到并启动本机服务。
set -euo pipefail

cd "$(dirname "$0")/.."

FLUTTER="${FLUTTER:-}"
if [ -z "$FLUTTER" ]; then
  if command -v flutter >/dev/null 2>&1; then
    FLUTTER="$(command -v flutter)"
  else
    echo "找不到 flutter；请设置 FLUTTER=/path/to/flutter" >&2
    exit 1
  fi
fi

echo "==> 构建 meshd (release)"
cargo build --release -p meshdesk-daemon

echo "==> 构建 Flutter Linux 发行版"
(cd app && "$FLUTTER" build linux --release)

bundle="app/build/linux/x64/release/bundle"
cp target/release/meshd "$bundle/meshd"
chmod +x "$bundle/meshd"

echo "==> 打包完成：$bundle"
echo "运行：$bundle/meshdesk"
