import 'dart:convert';
import 'dart:io';

import 'package:archive/archive_io.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:path_provider/path_provider.dart';

import 'pb.dart';

/// Релиз для одной платформы в секции `platforms` манифеста update.json.
class PlatformRelease {
  const PlatformRelease({required this.versionName, required this.url});

  final String versionName;
  final String url;
}

/// Манифест обновления на сервере: `update.json` в `pb_public` PocketBase.
///
/// Поля верхнего уровня (versionCode/versionName/url/notes) — для Android;
/// старые Android-клиенты игнорируют неизвестное поле `platforms`.
/// `platforms` — записи для desktop: {"linux": {...}, "windows": {...},
/// "macos": {...}} с versionName и url архива.
class AppUpdate {
  const AppUpdate({
    required this.versionCode,
    required this.versionName,
    required this.url,
    required this.notes,
    this.platforms = const {},
  });

  final int versionCode;
  final String versionName;
  final String url;
  final String notes;
  final Map<String, PlatformRelease> platforms;

  factory AppUpdate.fromJson(Map<String, dynamic> json) {
    final platforms = <String, PlatformRelease>{};
    final raw = json['platforms'];
    if (raw is Map) {
      for (final entry in raw.entries) {
        if (entry.value is Map) {
          final m = entry.value as Map;
          platforms[entry.key.toString()] = PlatformRelease(
            versionName: (m['versionName'] ?? '').toString(),
            url: (m['url'] ?? '').toString(),
          );
        }
      }
    }
    return AppUpdate(
      versionCode: (json['versionCode'] as num?)?.toInt() ?? 0,
      versionName: (json['versionName'] ?? '').toString(),
      url: (json['url'] ?? '').toString(),
      notes: (json['notes'] ?? '').toString(),
      platforms: platforms,
    );
  }

  /// URL для скачивания обновления текущей платформы:
  /// Android → url (APK), desktop → url архива из platforms, иначе null.
  String? downloadUrl() {
    if (Platform.isAndroid) return url.isEmpty ? null : url;
    return desktopRelease()?.url;
  }

  /// Релиз для текущей desktop-платформы или null, если его нет.
  PlatformRelease? desktopRelease() {
    final key = Platform.isLinux
        ? 'linux'
        : Platform.isWindows
            ? 'windows'
            : Platform.isMacOS
                ? 'macos'
                : null;
    if (key == null) return null;
    final release = platforms[key];
    if (release == null || release.url.isEmpty) return null;
    return release;
  }
}

/// Установленная версия.
/// - Android: из PackageInfo (versionCode/versionName)
/// - Desktop (Linux/Windows/macOS): из файла `version.txt` рядом с бинарником
///   (создаётся при сборке), иначе "dev".
class InstalledVersion {
  const InstalledVersion({
    required this.versionCode,
    required this.versionName,
  });

  final int versionCode;
  final String versionName;
}

/// In-app обновления:
/// - Android: APK с сервера + системный установщик (MethodChannel)
/// - Desktop (Linux/Windows/macOS): архив с сервера + замена файлов
///   рядом с бинарником + перезапуск
/// - iOS: вне скоупа (App Store / TestFlight)
class UpdateService {
  static const _channel = MethodChannel('meshcall/update');

  /// Версия для desktop: из файла `version.txt` рядом с бинарником.
  static String _desktopVersion() {
    try {
      final dir = File(Platform.resolvedExecutable).parent;
      final versionFile = File('${dir.path}/version.txt');
      if (versionFile.existsSync()) {
        return versionFile.readAsStringSync().trim();
      }
    } catch (_) {}
    return 'dev';
  }

  static Future<InstalledVersion> installed() async {
    // Web (PWA): version.txt/PackageInfo недоступны — отдаём «dev».
    if (kIsWeb) {
      return const InstalledVersion(versionCode: 0, versionName: 'dev');
    }
    if (Platform.isAndroid) {
      try {
        final map =
            await _channel.invokeMethod<Map<dynamic, dynamic>>('getVersion');
        if (map == null) {
          return const InstalledVersion(versionCode: 0, versionName: '?');
        }
        return InstalledVersion(
          versionCode: (map['versionCode'] as num?)?.toInt() ?? 0,
          versionName: (map['versionName'] ?? '?').toString(),
        );
      } on PlatformException {
        return const InstalledVersion(versionCode: 0, versionName: '?');
      }
    }
    // Desktop: versionCode=0, versionName из файла или "dev".
    return InstalledVersion(versionCode: 0, versionName: _desktopVersion());
  }

  /// null — уже последняя версия, иначе — доступное обновление.
  static Future<AppUpdate?> check() async {
    // Web (PWA): обновления идут через service worker, не через update.json.
    if (kIsWeb) return null;
    final current = await installed();
    final uri = Uri.parse('$kPocketBaseUrl/update.json').replace(
      queryParameters: {'t': '${DateTime.now().millisecondsSinceEpoch}'},
    );
    final resp = await http.get(uri).timeout(const Duration(seconds: 15));
    if (resp.statusCode != 200) {
      throw StateError('update.json: HTTP ${resp.statusCode}');
    }
    final json = jsonDecode(utf8.decode(resp.bodyBytes));
    if (json is! Map<String, dynamic>) {
      throw StateError('update.json: неверный формат');
    }
    final update = AppUpdate.fromJson(json);

    if (Platform.isAndroid) {
      if (update.versionCode <= current.versionCode || update.url.isEmpty) {
        return null;
      }
      return update;
    }
    if (Platform.isIOS) {
      // iPhone: обновления только через App Store / TestFlight.
      return null;
    }

    final release = update.desktopRelease();
    if (release == null) return null;
    // Dev-сборка (без version.txt) — всегда «есть обновление».
    if (current.versionName == 'dev') return update;
    if (_compareVersions(release.versionName, current.versionName) <= 0) {
      return null;
    }
    return update;
  }

  /// Сравнение semver-подобных строк «1.2.3»: числовая посимвольная.
  /// При равных частях короче = старше. Нечитаемые части = 0.
  /// Суффиксы вида «+27» (build number) отбрасываются — иначе старые версии
  /// с суффиксом сравнивались бы неверно и обновление не предлагалось.
  static int _compareVersions(String a, String b) {
    final pa = _versionParts(a);
    final pb = _versionParts(b);
    for (var i = 0; i < 3; i++) {
      final va = i < pa.length ? pa[i] : 0;
      final vb = i < pb.length ? pb[i] : 0;
      if (va != vb) return va - vb;
    }
    return 0;
  }

  static List<int> _versionParts(String v) {
    final cleaned = v.trim().split('+').first;
    return cleaned
        .split('.')
        .map((p) => int.tryParse(p.trim()) ?? 0)
        .toList();
  }

  /// Скачивание файла обновления в кэш; onProgress — 0..1, байт, всего
  /// (-1 если неизвестно). Имя файла берётся из url.
  static Future<File> download(
    String url, {
    void Function(double progress, int downloaded, int total)? onProgress,
  }) async {
    final dir = await getTemporaryDirectory();
    final updatesDir = Directory('${dir.path}/updates');
    if (!updatesDir.existsSync()) {
      updatesDir.createSync(recursive: true);
    }
    final name = Uri.parse(url).pathSegments.last;
    final file = File(
      '${updatesDir.path}/${name.isEmpty ? 'meshcall2-update' : name}',
    );

    final client = http.Client();
    try {
      final resp = await client
          .send(http.Request('GET', Uri.parse(url)))
          .timeout(const Duration(seconds: 30));
      if (resp.statusCode != 200) {
        throw StateError('HTTP ${resp.statusCode}');
      }
      final total = resp.contentLength ?? -1;
      var downloaded = 0;
      final sink = file.openWrite();
      try {
        await for (final chunk in resp.stream) {
          sink.add(chunk);
          downloaded += chunk.length;
          onProgress?.call(
            total > 0 ? downloaded / total : 0,
            downloaded,
            total,
          );
        }
      } finally {
        await sink.close();
      }
      return file;
    } finally {
      client.close();
    }
  }

  /// Установка: Android — системный установщик; desktop — замена файлов
  /// и перезапуск (процесс завершается сам).
  static Future<void> install(File archive) async {
    if (Platform.isAndroid) {
      await _channel.invokeMethod<bool>('installApk', {'path': archive.path});
      return;
    }
    if (Platform.isWindows) {
      await _installWindows(archive);
    } else if (Platform.isMacOS) {
      await _installMacOS(archive);
    } else if (Platform.isLinux) {
      await _installLinux(archive);
    }
  }

  static Future<Directory> _stagingDir(String tag) async {
    final dir = await getTemporaryDirectory();
    final staging = Directory(
      '${dir.path}/updates/staging-$tag-${DateTime.now().millisecondsSinceEpoch}',
    );
    if (staging.existsSync()) {
      staging.deleteSync(recursive: true);
    }
    staging.createSync(recursive: true);
    return staging;
  }

  /// Linux: tar.gz архив с содержимым bundle. Заменяем файлы рядом с
  /// бинарником (запущенный exe/.so нельзя перезаписать на месте — сначала
  /// удаляем (unlink разрешён), потом копируем новый), перезапускаем.
  static Future<void> _installLinux(File archive) async {
    final exe = Platform.resolvedExecutable;
    final installDir = File(exe).parent;
    final staging = await _stagingDir('linux');

    final res = await Process.run(
      'tar',
      ['-xzf', archive.path, '-C', staging.path],
    );
    if (res.exitCode != 0) {
      throw StateError('Не удалось распаковать обновление: ${res.stderr}');
    }

    await for (final entity in Directory(staging.path).list(recursive: true)) {
      if (entity is! File) continue;
      final rel = entity.path.substring(staging.path.length + 1);
      final target = File('${installDir.path}/$rel');
      if (target.existsSync()) {
        await target.delete();
      }
      await target.parent.create(recursive: true);
      await entity.copy(target.path);
      // Copy не переносит права — восстанавливаем (бинарник должен быть +x).
      final mode = await Process.run('stat', ['-c', '%a', entity.path]);
      if (mode.exitCode == 0) {
        await Process.run('chmod', [(mode.stdout as String).trim(), target.path]);
      }
    }

    // Новый процесс переживает выход старого (detached).
    await Process.start(exe, const [], mode: ProcessStartMode.detached);
    exit(0);
  }

  /// Windows: zip-архив с содержимым папки Release. Запущенный exe нельзя
  /// перезаписать — вспомогательный PowerShell-скрипт дожидается выхода
  /// процесса, копирует файлы (robocopy с ретраями) и запускает новое
  /// приложение. Скрипт — чистый ASCII: пути передаются в base64 и
  /// декодируются внутри PowerShell, поэтому кириллица в имени пользователя
  /// или пути установки и кодировка PowerShell 5.1 его не ломают.
  /// Каждый шаг пишется в %TEMP%\meshcall2-update.log; приложение
  /// перезапускается в любом случае, даже если копирование упало.
  static Future<void> _installWindows(File archive) async {
    final exe = Platform.resolvedExecutable;
    final installDir = File(exe).parent.path;
    final staging = await _stagingDir('windows');

    final bytes = await File(archive.path).readAsBytes();
    final zip = ZipDecoder().decodeBytes(bytes);
    extractArchiveToDisk(zip, staging.path);

    String b64(String s) => base64Encode(utf8.encode(s));
    final script = File(
      '${Directory.systemTemp.path}/meshcall2-update-$pid.ps1',
    );
    final buf = StringBuffer()
      ..writeln(r'$ErrorActionPreference = "Continue"')
      ..writeln(
        r'function B64([string]$v) { return [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String($v)) }',
      )
      ..writeln(
        r'function Log([string]$m) { try { Add-Content -LiteralPath (Join-Path $env:TEMP "meshcall2-update.log") -Value ((Get-Date -Format o) + " " + $m) } catch {} }',
      )
      ..writeln("${r'$staging = B64 '}'${b64(staging.path)}'")
      ..writeln("${r'$install = B64 '}'${b64(installDir)}'")
      ..writeln("${r'$exe = B64 '}'${b64(exe)}'")
      ..writeln("${r'$scriptPath = B64 '}'${b64(script.path)}'")
      ..writeln('Log "update start pid=$pid"')
      ..writeln(
        'try { Wait-Process -Id $pid -ErrorAction SilentlyContinue } catch { Log ("wait: " + \$_) }',
      )
      ..writeln(r'Start-Sleep -Milliseconds 800')
      ..writeln(
        r'$robo = Join-Path $env:SystemRoot "System32\robocopy.exe"',
      )
      // /E — каталоги, /IS /IT — перезапись даже при совпадении, /R:10 /W:2 —
      // ретраи на занятых файлах, /NP /NFL /NDL /NJH /NJS — без вывода.
      // Коды 0–7 = успех (robocopy возвращает >0 при успехе!).
      ..writeln(
        r'& $robo $staging $install /E /IS /IT /R:10 /W:2 /NP /NFL /NDL /NJH /NJS 2>$null | Out-Null',
      )
      ..writeln(r'$code = $LASTEXITCODE')
      ..writeln(r'Log ("robocopy exit=" + $code)')
      ..writeln(r'if ($code -ge 8) { Log ("COPY FAILED rc=" + $code) }')
      ..writeln(
        r'try { Remove-Item -LiteralPath $staging -Recurse -Force -ErrorAction SilentlyContinue } catch { Log ("rm staging: " + $_) }',
      )
      ..writeln(
        r'try { Remove-Item -LiteralPath $scriptPath -Force -ErrorAction SilentlyContinue } catch {}',
      )
      ..writeln(
        r'try { Start-Process -FilePath $exe -WorkingDirectory (Split-Path -LiteralPath $exe) } catch { Log ("restart: " + $_) }',
      )
      ..writeln(r'Log "update end"');
    // BOM не обязателен (скрипт чисто ASCII), но оставляем для надёжности.
    await script.writeAsString('\uFEFF$buf', flush: true);

    final ps = _powershellExe();
    await Process.start(
      ps,
      ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', script.path],
      mode: ProcessStartMode.detached,
    );
    exit(0);
  }

  /// Полный путь к powershell.exe (не полагаемся на PATH).
  static String _powershellExe() {
    if (Platform.environment.containsKey('SystemRoot')) {
      final p = '${Platform.environment['SystemRoot']}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe';
      if (File(p).existsSync()) return p;
    }
    return 'powershell';
  }

  /// macOS: zip с .app (создан ditto --keepParent). Стараый .app
  /// переименовываем (_rename_ запущенного разрешён), распаковываем новый
  /// через системный ditto (сохраняет симлинки/права), запускаем, выходим.
  static Future<void> _installMacOS(File archive) async {
    final exe = Platform.resolvedExecutable;
    // .../meshcall2.app/Contents/Meshcall/meshcall2 → ищем .app выше.
    var dir = Directory(File(exe).parent.path);
    Directory? app;
    while (true) {
      if (dir.path.split(Platform.pathSeparator).last.endsWith('.app')) {
        app = dir;
        break;
      }
      final parent = dir.parent;
      if (parent.path == dir.path) {
        throw StateError('Приложение запущено не внутри .app');
      }
      dir = parent;
    }

    final staging = await _stagingDir('macos');
    final res = await Process.run(
      'ditto',
      ['-x', '-k', archive.path, staging.path],
    );
    if (res.exitCode != 0) {
      throw StateError('Не удалось распаковать обновление: ${res.stderr}');
    }
    final newApp = Directory('${staging.path}/meshcall2.app');
    if (!newApp.existsSync()) {
      throw StateError('В архиве обновления нет meshcall2.app');
    }

    final old = '${app.path}.old';
    final oldDir = Directory(old);
    if (oldDir.existsSync()) {
      await oldDir.delete(recursive: true);
    }
    final rename = await Process.run('mv', [app.path, old]);
    if (rename.exitCode != 0) {
      throw StateError('Не удалось заменить приложение: ${rename.stderr}');
    }
    final copy = await Process.run('ditto', [newApp.path, app.path]);
    if (copy.exitCode != 0) {
      // Откат: возвращаем старую версию.
      await Process.run('mv', [old, app.path]);
      throw StateError('Не удалось распаковать новую версию: ${copy.stderr}');
    }

    await Process.start(
      '${app.path}/Contents/MacOS/meshcall2',
      const [],
      mode: ProcessStartMode.detached,
    );
    exit(0);
  }
}
