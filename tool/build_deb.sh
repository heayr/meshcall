#!/usr/bin/env bash
# Сборка системного .deb-пакета Meshcall для Ubuntu/Debian (amd64).
#
# Использование: tool/build_deb.sh ["заметки"]
# Результат: build/meshcall2_<version>_amd64.deb
#
# Пакет кладёт бандл Flutter в /opt/meshcall2, симлинк /usr/bin/meshcall2,
# .desktop-ярлык и иконки hicolor. В отличие от tar.gz (формат внутри-
# приложенческого авто-обновления) это полноценный системный установщик:
#   sudo apt install ./meshcall2_<version>_amd64.deb
#
# Требования: flutter build linux (бандл), dpkg-deb, ImageMagick (convert).
set -euo pipefail
cd "$(dirname "$0")/.."

unset http_proxy https_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY all_proxy || true

BUNDLE="build/linux/x64/release/bundle"
EXE="$BUNDLE/meshcall2"
if [ ! -x "$EXE" ]; then
  echo "Нет бандла $EXE — сначала: flutter build linux --release" >&2
  exit 1
fi

VERSION_NAME="$(sed -n 's/^version: \([0-9][0-9.]*\).*/\1/p' pubspec.yaml | head -1)"
if [ -z "$VERSION_NAME" ]; then
  echo "Не удалось определить версию из pubspec.yaml" >&2
  exit 1
fi
# version.txt рядом с бинарником — источник версии для desktop in-app update.
printf '%s\n' "$VERSION_NAME" >"$BUNDLE/version.txt"

PKG="meshcall2"
ARCH="amd64"
OUT="build/${PKG}_${VERSION_NAME}_${ARCH}.deb"
ROOT="build/deb-root"

rm -rf "$ROOT"
mkdir -p "$ROOT/DEBIAN"

# --- Файлы приложения -------------------------------------------------------
# Бандл → /opt/meshcall2 (бинарник, lib/, data/, version.txt).
mkdir -p "$ROOT/opt/$PKG"
cp -a "$BUNDLE/." "$ROOT/opt/$PKG/"

# Симлинк в PATH. Dart Platform.resolvedExecutable резолвит /proc/self/exe,
# поэтому авто-обновление пишет рядом с реальным бинарником в /opt/meshcall2.
mkdir -p "$ROOT/usr/bin"
ln -sfn "/opt/$PKG/meshcall2" "$ROOT/usr/bin/$PKG"

# Иконки hicolor (несколько размеров).
for s in 16 24 32 48 64 128 256 512; do
  mkdir -p "$ROOT/usr/share/icons/hicolor/${s}x${s}/apps"
  cp "packaging/icons/${PKG}-${s}.png" \
     "$ROOT/usr/share/icons/hicolor/${s}x${s}/apps/${PKG}.png"
done

# .desktop-ярлык.
mkdir -p "$ROOT/usr/share/applications"
cat >"$ROOT/usr/share/applications/${PKG}.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Meshcall
GenericName=Мессенджер
Comment=Видеозвонки и чаты
Exec=/usr/bin/meshcall2
Icon=meshcall2
Terminal=false
Categories=Network;InstantMessaging;VideoConference;Chat;
StartupNotify=true
Keywords=chat;video;call;meshcall;
EOF

# --- Служебные скрипты dpkg -------------------------------------------------
# postinst: обновить кэш иконок/меню; дать пользователю, запустившему sudo,
# запись в /opt/meshcall2, чтобы внутри-приложенческое авто-обновление работало.
cat >"$ROOT/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e

# Кэш иконок и база .desktop (если утилиты есть).
if [ -x /usr/bin/gtk-update-icon-cache ]; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
if [ -x /usr/bin/update-desktop-database ]; then
  update-desktop-database -q /usr/share/applications || true
fi

# Внутри-приложенческое обновление пишет в каталог установки. Если ставили
# через sudo — отдаём каталог тому пользователю, чтобы апдейт из приложения
# не упирался в права root.
if [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != "root" ] && id "$SUDO_USER" >/dev/null 2>&1; then
  chown -R "$SUDO_USER":"$(id -gn "$SUDO_USER")" /opt/meshcall2 || true
fi

exit 0
EOF
chmod 755 "$ROOT/DEBIAN/postinst"

# postrm: обновить базу меню при удалении.
cat >"$ROOT/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if [ -x /usr/bin/update-desktop-database ]; then
  update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF
chmod 755 "$ROOT/DEBIAN/postrm"

# --- control ----------------------------------------------------------------
INSTALLED_SIZE="$(du -sk "$ROOT" | awk '{print $1}')"

cat >"$ROOT/DEBIAN/control" <<EOF
Package: meshcall2
Version: ${VERSION_NAME}
Architecture: ${ARCH}
Maintainer: heayr <meshcall@localhost>
Installed-Size: ${INSTALLED_SIZE}
Section: net
Priority: optional
Depends: libgtk-3-0, libglib2.0-0, libgstreamer1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav
Description: Meshcall — видеозвонки и чаты
 Мессенджер с голосовыми и видеозвонками (WebRTC), чатами и
 контактами. Системный установщик для Ubuntu/Debian.
EOF

# --- Сборка -----------------------------------------------------------------
# xz компактнее, но не во всех версиях dpkg; при неудаче — стандартный gzip.
mkdir -p build
if ! dpkg-deb --build --root-owner-group --compression=xz "$ROOT" "$OUT" 2>/dev/null; then
  dpkg-deb --build --root-owner-group "$ROOT" "$OUT"
fi

echo "Готово: $OUT"
echo "Установка: sudo apt install ./$OUT"