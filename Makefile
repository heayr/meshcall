# meshcall — цикл сборки/тестирования на реальном Android-устройстве (ADB).
#
#   make apk            — собрать APK (по умолчанию arm64-v8a, release)
#   make install        — собрать и установить на устройство
#   make launch         — запустить приложение на устройстве
#   make logs           — logcat (выход: Ctrl+C)
#   make run            — полный цикл: apk → install → запуск → логи
#   make wifi           — перевести ADB в Wi-Fi режим (adb tcpip 5555, нужен USB один раз)
#   make connect IP=…   — подключить устройство по Wi-Fi (после make wifi)
#   make devices        — список подключённых устройств
#   make clean          — удалить dist/android
#
# Несколько устройств: make run DEVICE=<serial>
# Другой ABI:          make apk ABI=x86_64

SHELL := /bin/bash
ANDROID_HOME ?= $(HOME)/Android/Sdk
ADB := $(ANDROID_HOME)/platform-tools/adb
PKG := org.meshcall
ACTIVITY := android.app.NativeActivity
OUT := dist/android
ABI ?= arm64-v8a

# Мёртвый прокси: каждый cargo через env -u (см. AGENTS.md)
UNSET_PROXY = env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy

# Имя APK вычисляется лениво (файл появляется после шага apk)
APK = $(firstword $(wildcard $(OUT)/meshcall-*-$(ABI).apk))
DEV = $(if $(DEVICE),-s $(DEVICE))

.PHONY: apk install launch logs run wifi connect devices clean

devices:
	$(ADB) devices -l

apk:
	$(UNSET_PROXY) ABI=$(ABI) android/build-apk.sh

install: apk
	@test -n "$(APK)" || { echo "APK не найден в $(OUT)" >&2; exit 1; }
	$(ADB) $(DEV) install -r "$(APK)"

launch:
	$(ADB) $(DEV) shell am start -n $(PKG)/$(ACTIVITY)

logs:
	$(ADB) $(DEV) logcat -v time

run: install
	$(ADB) $(DEV) logcat -c
	$(ADB) $(DEV) shell am start -n $(PKG)/$(ACTIVITY)
	$(ADB) $(DEV) logcat -v time

wifi:
	$(ADB) $(DEV) tcpip 5555
	@echo "Кабель можно отключить. Дальше: make connect IP=<ip-телефона>"

connect:
	@test -n "$(IP)" || { echo "Укажи IP: make connect IP=192.168.1.50" >&2; exit 1; }
	$(ADB) connect $(IP):5555

clean:
	rm -rf $(OUT)
