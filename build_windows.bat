@echo off
rem Сборка Meshcall2 для Windows. Требуется Windows 10/11 + Visual Studio 2022
rem (Desktop development with C++) и Flutter SDK. Запускать из папки проекта.
setlocal

where flutter >nul 2>nul
if errorlevel 1 (
    echo [ОШИБКА] flutter не найден в PATH. Установите Flutter SDK и добавьте в PATH.
    exit /b 1
)

rem Проверяем, что Visual Studio с C++ виден через flutter doctor
flutter doctor -v > "%TEMP%\mc2_doctor.txt" 2>&1
findstr /C:"Visual Studio" "%TEMP%\mc2_doctor.txt" >nul
if errorlevel 1 (
    echo [ПРЕДУПРЕЖДЕНИЕ] flutter doctor не видит Visual Studio.
    echo Установите Visual Studio 2022 + "Desktop development with C++" и выполните:
    echo   flutter doctor --android-licenses / перезапустите терминал.
)

echo [1/3] flutter pub get...
call flutter pub get
if errorlevel 1 exit /b 1

echo [2/3] flutter build windows --release...
call flutter build windows --release
if errorlevel 1 exit /b 1

echo [3/3] Готово.exe: build\windows\x64\runner\Release\meshcall2.exe
echo       (вся папка Release — это приложение, запускать .exe из неё)
endlocal