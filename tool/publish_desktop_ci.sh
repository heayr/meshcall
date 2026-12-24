#!/usr/bin/env bash
# Публикация Windows/macOS десктоп-сборок из GitHub Release в in-app обновления.
#
# Использование: tool/publish_desktop_ci.sh <version> ["заметки релиза"]
# Пример: tool/publish_desktop_ci.sh 1.0.12
# Требует: gh (логин heayr), ssh-доступ `ms`.
#
# Берёт архивы из GitHub Release `desktop-v<version>` (создаётся workflow
# build_desktop.yml), кладёт на VPS и мерджит platforms.linux/windows/macos
# в update.json, не трогая Android-поля.
set -euo pipefail
cd "$(dirname "$0")/.."

unset http_proxy https_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY all_proxy || true

VERSION="${1:?Использование: publish_desktop_ci.sh <version> [notes]}"
NOTES="${2:-Обновление Meshcall}"
export PATH="$HOME/.local/bin:$PATH"

TAG="desktop-v${VERSION}"
TMPDIR="$(mktemp -d)"
TMP=""
trap 'rm -rf "$TMPDIR" ${TMP:+"$TMP"}' EXIT

# Скачиваем артефакты из релиза (или из артефактов последнего run, если релиза нет).
if gh release view "$TAG" --repo heayr/meshcall >/dev/null 2>&1; then
  gh release download "$TAG" --repo heayr/meshcall \
    -p 'meshcall2-windows.zip' -p 'meshcall2-macos.zip' -p 'meshcall2-linux.tar.gz' \
    -D "$TMPDIR"
else
  RUN_ID="$(gh run list --repo heayr/meshcall --branch meshcall2 --workflow build_desktop.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
  gh run download "$RUN_ID" --repo heayr/meshcall -n meshcall2-windows -D "$TMPDIR"
  gh run download "$RUN_ID" --repo heayr/meshcall -n meshcall2-macos -D "$TMPDIR"
  gh run download "$RUN_ID" --repo heayr/meshcall -n meshcall2-linux -D "$TMPDIR"
fi

WIN_FILE="meshcall2-windows.zip"
MAC_FILE="meshcall2-macos.zip"
LINUX_FILE="meshcall2-linux.tar.gz"
for f in "$WIN_FILE" "$MAC_FILE" "$LINUX_FILE"; do
  if [ ! -s "$TMPDIR/$f" ]; then
    echo "Не найден артефакт $f" >&2
    exit 1
  fi
  scp "$TMPDIR/$f" "ms:/opt/meshcall/pb_public/$f"
done

# Мердж platforms.linux/windows/macos в update.json (Android-поля сохраняем).
TMP="$(mktemp)"
ssh ms 'cat /opt/meshcall/pb_public/update.json' >"$TMP"
python3 - "$VERSION" "$WIN_FILE" "$MAC_FILE" "$LINUX_FILE" "$NOTES" "$TMP" <<'PY'
import json
import sys

version, win_file, mac_file, linux_file, notes, path = sys.argv[1:7]
with open(path, encoding="utf-8") as f:
    data = json.load(f)

platforms = data.setdefault("platforms", {})
platforms["windows"] = {
    "versionName": version,
    "url": f"https://ms.nologs.website/pb/{win_file}",
}
platforms["macos"] = {
    "versionName": version,
    "url": f"https://ms.nologs.website/pb/{mac_file}",
}
platforms["linux"] = {
    "versionName": version,
    "url": f"https://ms.nologs.website/pb/{linux_file}",
}
data["notes"] = notes

with open(path, "w", encoding="utf-8") as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
scp "$TMP" ms:/opt/meshcall/pb_public/update.json
echo "Готово: https://ms.nologs.website/pb/update.json (platforms.linux/windows/macos = ${VERSION})"