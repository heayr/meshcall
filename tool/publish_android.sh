#!/usr/bin/env bash
# Сборка release APK (arm64-v8a) и выкладка в in-app обновления на VPS.
#
# Использование: tool/publish_android.sh ["заметки релиза"]
# Требует: JDK 21, android/key.properties (release-ключ, не в репо),
#          aapt2 из Android SDK, ssh-доступ `ms`.
#
# Ловушка versionCode: `--split-per-abi` добавляет +2000 для arm64-v8a
# (pubspec 1.0.4+5 → установленный versionCode 2005). Скрипт берёт
# фактический versionCode из собранного APK через aapt2 и пишет его
# в update.json — вручную эту цифру вводить не нужно.
set -euo pipefail
cd "$(dirname "$0")/.."

export JAVA_HOME="${JAVA_HOME:-/usr/lib/jvm/java-21-openjdk-amd64}"
unset http_proxy https_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY all_proxy || true

NOTES="${1:-Обновление Meshcall}"

if [ ! -f android/key.properties ]; then
  echo "ВНИМАНИЕ: android/key.properties не найден — APK будет подписан debug-ключом" >&2
fi

flutter build apk --release --split-per-abi

APK="build/app/outputs/flutter-apk/app-arm64-v8a-release.apk"
AAPT="$(ls -d "$HOME"/Android/Sdk/build-tools/*/aapt2 2>/dev/null | sort -V | tail -1 || true)"
if [ -z "$AAPT" ] || [ ! -x "$AAPT" ]; then
  echo "Не найден aapt2 в ~/Android/Sdk/build-tools — установите Android SDK build-tools" >&2
  exit 1
fi

# sed читает весь вывод (head закрыл бы pipe → SIGPIPE при pipefail).
BADGING="$("$AAPT" dump badging "$APK" | sed -n '1p')"
VERSION_CODE="$(printf '%s' "$BADGING" | sed -n "s/.*versionCode='\([0-9]*\)'.*/\1/p")"
VERSION_NAME="$(printf '%s' "$BADGING" | sed -n "s/.*versionName='\([^']*\)'.*/\1/p")"
if [ -z "$VERSION_CODE" ]; then
  echo "Не удалось определить versionCode из APK" >&2
  exit 1
fi

# Постоянная ссылка: APK всегда под одним именем meshcall2.apk (обновляется
# при каждом релизе), версию отслеживает update.json. Старые версионные файлы
# на сервере остаются для отката.
FILE="meshcall2.apk"
echo "Публикую Meshcall ${VERSION_NAME} (versionCode=${VERSION_CODE}) → ${FILE}"
scp "$APK" "ms:/opt/meshcall/pb_public/${FILE}"

TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT
# Читаем текущий update.json, чтобы сохранить секцию `platforms` (desktop).
ssh ms 'cat /opt/meshcall/pb_public/update.json 2>/dev/null' >"$TMP" || true
python3 - "$VERSION_CODE" "$VERSION_NAME" "$FILE" "$NOTES" "$TMP" <<'PY'
import json
import sys

code, name, file_name, notes, path = sys.argv[1:6]
try:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if not isinstance(data, dict):
        data = {}
except Exception:
    data = {}
data["versionCode"] = int(code)
data["versionName"] = name
data["url"] = f"https://ms.nologs.website/pb/{file_name}"
data["notes"] = notes
with open(path, "w", encoding="utf-8") as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
scp "$TMP" ms:/opt/meshcall/pb_public/update.json
echo "Готово: https://ms.nologs.website/pb/update.json"
