#!/usr/bin/env bash
# 构建 Debian 安装包（.deb）：先跑 package-linux.sh 生成发行包，再装入
# /opt/meshdesk，并附带桌面入口、图标和 uinput 权限规则。
set -euo pipefail

cd "$(dirname "$0")/.."

VERSION="${VERSION:-0.1.0}"
ARCH="$(dpkg --print-architecture)"
BUNDLE="app/build/linux/x64/release/bundle"
OUT="dist"
STAGE="$OUT/deb/meshdesk_${VERSION}_${ARCH}"

echo "==> 构建发行包"
FLUTTER="${FLUTTER:-}" ./scripts/package-linux.sh

if [ ! -f packaging/meshdesk.png ]; then
  echo "缺少 packaging/meshdesk.png（应用图标）" >&2
  exit 1
fi

echo "==> 组装 deb 目录"
rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN" \
  "$STAGE/opt/meshdesk" \
  "$STAGE/usr/bin" \
  "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/256x256/apps" \
  "$STAGE/usr/share/doc/meshdesk" \
  "$STAGE/usr/lib/udev/rules.d"

cp -a "$BUNDLE/." "$STAGE/opt/meshdesk/"
ln -sf /opt/meshdesk/meshdesk "$STAGE/usr/bin/meshdesk"
install -m 0644 packaging/meshdesk.png "$STAGE/usr/share/icons/hicolor/256x256/apps/meshdesk.png"
install -m 0644 README.md "$STAGE/usr/share/doc/meshdesk/README.md"
install -m 0644 ARCHITECTURE.md "$STAGE/usr/share/doc/meshdesk/ARCHITECTURE.md"

cat > "$STAGE/usr/share/applications/meshdesk.desktop" <<'EOF'
[Desktop Entry]
Name=MeshDesk
Comment=一套键鼠与屏幕布局在多台电脑间统一协作
Exec=/opt/meshdesk/meshdesk
Icon=meshdesk
Terminal=false
Type=Application
Categories=Utility;Network;
StartupWMClass=meshdesk
EOF

cat > "$STAGE/usr/lib/udev/rules.d/60-meshdesk-uinput.rules" <<'EOF'
# MeshDesk 在 Wayland 下通过 uinput 注入键鼠；让本地桌面用户可写 /dev/uinput。
KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="input", MODE="0660", TAG+="uaccess"
EOF

cat > "$STAGE/DEBIAN/control" <<EOF
Package: meshdesk
Version: ${VERSION}-1
Section: utils
Priority: optional
Architecture: ${ARCH}
Maintainer: Owen <owen@localhost>
Depends: libgtk-3-0 | libgtk-3-0t64, libglib2.0-0 | libglib2.0-0t64, libpango-1.0-0, libcairo2, libgdk-pixbuf-2.0-0 | libgdk-pixbuf2.0-0, libstdc++6, libepoxy0, libxi6
Installed-Size: $(du -sk "$STAGE/opt/meshdesk" | cut -f1)
Description: MeshDesk - one keyboard and mouse across machines
 MeshDesk lets one keyboard and mouse control multiple computers over the
 local network: crossing screen edges switches focus, remote screen-less
 machines open in separate viewer windows, and clipboard syncs automatically.
 It is built with a Rust daemon (meshd) and a Flutter desktop client.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF
chmod 0755 "$STAGE/DEBIAN/postinst"

echo "==> 打包 .deb"
mkdir -p "$OUT"
dpkg-deb --root-owner-group -b "$STAGE" "$OUT/meshdesk_${VERSION}_${ARCH}.deb" >/dev/null
echo "==> 完成：$OUT/meshdesk_${VERSION}_${ARCH}.deb"
dpkg-deb -I "$OUT/meshdesk_${VERSION}_${ARCH}.deb" | sed -n '1,12p'
