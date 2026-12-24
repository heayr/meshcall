#!/usr/bin/env bash
# Сборка Linux-релиза и выкладка в in-app обновления на VPS.
#
# Использование: tool/publish_desktop.sh ["заметки релиза"]
# Требует: flutter (Linux desktop), ssh-доступ `ms`.
#
# Манифест update.json: верхний уровень (versionCode/versionName/url) —
# Android; поле `platforms.linux` — desktop-релиз {versionName, url}.
# Скриптmerджит platforms в существующий update.json, не трогая Android.
set -euo pipefail
cd "$(dirname "$0")/.."

unset http_proxy https_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY all_proxy || true

NOTES="${1:-Обновление Meshcall}"

flutter build linux --release

BUNDLE="build/linux/x64/release/bundle"
EXE="$BUNDLE/meshcall2"
if [ ! -x "$EXE" ]; then
  echo "Не найден бинарник $EXE" >&2
  exit 1
fi

# version.txt рядом с бинарником — источник версии для desktop in-app update.
VERSION_NAME="$(sed -n 's/^version: \([0-9][0-9.]*\).*/\1/p' pubspec.yaml | head -1)"
if [ -z "$VERSION_NAME" ]; then
  echo "Не удалось определить версию из pubspec.yaml" >&2
  exit 1
fi
printf '%s\n' "$VERSION_NAME" >"$BUNDLE/version.txt"

# Архив = содержимое bundle (установщик заменяет файлы рядом с бинарником).
ARCHIVE="build/meshcall2-linux.tar.gz"
tar -czf "$ARCHIVE" -C "$BUNDLE" .

FILE="meshcall2-linux.tar.gz"
echo "Публикую Meshcall ${VERSION_NAME} (linux) → ${FILE}"
scp "$ARCHIVE" "ms:/opt/meshcall/pb_public/${FILE}"

# Мердж platforms.linux в update.json (Android-поля сохраняем).
TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT
ssh ms 'cat /opt/meshcall/pb_public/update.json' >"$TMP"
python3 - "$VERSION_NAME" "$FILE" "$NOTES" "$TMP" <<'PY'
import json
import sys

name, file_name, notes, path = sys.argv[1:5]
with open(path, encoding="utf-8") as f:
    data = json.load(f)

platforms = data.setdefault("platforms", {})
platforms["linux"] = {
    "versionName": name,
    "url": f"https://ms.nologs.website/pb/{file_name}",
}
data["notes"] = notes

with open(path, "w", encoding="utf-8") as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
scp "$TMP" ms:/opt/meshcall/pb_public/update.json
echo "Готово: https://ms.nologs.website/pb/update.json"