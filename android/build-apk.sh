#!/usr/bin/env bash
# Сборка Android APK meshcall без Gradle (Java: MeshActivity — JNI-мост IME):
#   cargo-ndk -> libmeshcall.so  (release, arm64-v8a)
#   aapt2     -> base.apk        (манифест, без ресурсов/иконки — alpha)
#   zip -0    -> .so внутрь APK  (extractNativeLibs=false => без сжатия)
#   zipalign  -> выравнивание .so по странице
#   apksigner -> подпись debug-ключом (~/.android/debug.keystore)
#
# Использование:
#   android/build-apk.sh                 # arm64-v8a, release
#   ABI=x86_64 android/build-apk.sh      # другой ABI
#   DEBUG=1 android/build-apk.sh         # debug-профиль (для отладки)
set -euo pipefail
cd "$(dirname "$0")/.."

: "${ANDROID_HOME:=$HOME/Android/Sdk}"
: "${ANDROID_NDK_HOME:=$ANDROID_HOME/ndk/27.0.12077973}"
: "${JAVA_HOME:=/usr/lib/jvm/java-17-openjdk-amd64}"
ABI="${ABI:-arm64-v8a}"
PLATFORM="${PLATFORM:-26}"
MIN_SDK="${MIN_SDK:-26}"
TARGET_SDK="${TARGET_SDK:-35}"
BUILD_TOOLS="${BUILD_TOOLS:-35.0.0}"
VERSION="${VERSION:-0.1.0-alpha.4}"
VERSION_CODE="${VERSION_CODE:-4}"
CARGO_PROFILE="${CARGO_PROFILE:-release}"
[ "${DEBUG:-0}" = "1" ] && CARGO_PROFILE=debug
export ANDROID_HOME ANDROID_NDK_HOME JAVA_HOME

AAPT2="$ANDROID_HOME/build-tools/$BUILD_TOOLS/aapt2"
ZIPALIGN="$ANDROID_HOME/build-tools/$BUILD_TOOLS/zipalign"
APKSIGNER="$ANDROID_HOME/build-tools/$BUILD_TOOLS/apksigner"
ANDROID_JAR="$ANDROID_HOME/platforms/android-$TARGET_SDK/android.jar"
for f in "$AAPT2" "$ZIPALIGN" "$APKSIGNER" "$ANDROID_JAR"; do
    [ -e "$f" ] || { echo "нет $f — проверь ANDROID_HOME/BUILD_TOOLS" >&2; exit 1; }
done

OUT="${OUT:-dist/android}"
PROFILE_FLAG=""
[ "$CARGO_PROFILE" = "release" ] && PROFILE_FLAG="--release"
mkdir -p "$OUT"
OUT_ABS="$(cd "$OUT" && pwd)"

echo "== 1/5: cargo-ndk ($ABI, $CARGO_PROFILE, API $PLATFORM)"
cargo ndk -t "$ABI" --platform "$PLATFORM" -o "$OUT/jniLibs" \
    build $PROFILE_FLAG -p meshcall

echo "== 2/5: aapt2 link (манифест + ресурсы: drawable/ic_launcher.png)"
"$AAPT2" compile --dir android/res -o "$OUT/res.zip"
"$AAPT2" link -I "$ANDROID_JAR" \
    --manifest android/AndroidManifest.xml \
    --min-sdk-version "$MIN_SDK" --target-sdk-version "$TARGET_SDK" \
    --version-code "$VERSION_CODE" --version-name "$VERSION" \
    -o "$OUT/base.apk" "$OUT/res.zip"

echo "== 3/6: classes.dex (MeshActivity.java — Java JNI-мост IME)"
D8="$ANDROID_HOME/build-tools/$BUILD_TOOLS/d8"
rm -rf "$OUT/dex"
mkdir -p "$OUT/dex/classes" "$OUT/dex/out"
"$JAVA_HOME/bin/javac" --release 8 -classpath "$ANDROID_JAR" \
    -d "$OUT/dex/classes" android/MeshActivity.java
# Все .class (включая вложенные MeshEdit/MeshInputConnection и анонимные Runnable) —
# d8 не принимает каталог, только файлы.
CLASSES=$(find "$OUT/dex/classes" -name '*.class')
"$D8" --min-api "$MIN_SDK" --lib "$ANDROID_JAR" --output "$OUT/dex/out" \
    $CLASSES >/dev/null
[ -f "$OUT/dex/out/classes.dex" ] || { echo "d8 не создал classes.dex" >&2; exit 1; }
(cd "$OUT/dex/out" && zip -0 -q "$OUT_ABS/base.apk" classes.dex)

echo "== 4/6: .so внутрь APK (store, путь lib/<abi>/ — требование PackageManager)"
rm -f "$OUT/base.apk.idsig"
mkdir -p "$OUT/stage/lib/$ABI"
cp "$OUT/jniLibs/$ABI/libmeshcall.so" "$OUT/stage/lib/$ABI/"
(cd "$OUT/stage" && zip -0 -q "$OUT_ABS/base.apk" "lib/$ABI/libmeshcall.so")
rm -rf "$OUT/stage"

echo "== 5/6: zipalign (page align)"
"$ZIPALIGN" -f -p 4 "$OUT/base.apk" "$OUT/aligned.apk"

echo "== 6/6: apksigner"
KS="${KS:-$HOME/.android/debug.keystore}"
if [ ! -f "$KS" ]; then
    mkdir -p "$(dirname "$KS")"
    keytool -genkeypair -keystore "$KS" -storepass android -keypass android \
        -alias androiddebugkey -dname "CN=Android Debug,O=Android,C=US" \
        -keyalg RSA -keysize 2048 -validity 10000 >/dev/null
fi
APK="$OUT/meshcall-$VERSION-$ABI.apk"
"$APKSIGNER" sign --ks "$KS" --ks-pass pass:android --key-pass pass:android \
    --ks-key-alias androiddebugkey --out "$APK" "$OUT/aligned.apk"

# Итоговый APK — в installers/ (корень репо, в .gitignore): единое место установщиков.
# (cwd скрипта = корень репо, строка cd выше)
mkdir -p installers
cp -f "$APK" "installers/meshcall-$VERSION-$ABI.apk"

"$APKSIGNER" verify "$APK" >/dev/null && echo "OK: $APK ($(du -h "$APK" | cut -f1))"
echo "Установщик: installers/meshcall-$VERSION-$ABI.apk"
