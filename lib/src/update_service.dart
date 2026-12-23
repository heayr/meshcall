import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:path_provider/path_provider.dart';

import 'pb.dart';

/// Манифест обновления на сервере: `update.json` в `pb_public` PocketBase.
class AppUpdate {
  const AppUpdate({
    required this.versionCode,
    required this.versionName,
    required this.url,
    required this.notes,
  });

  final int versionCode;
  final String versionName;
  final String url;
  final String notes;

  factory AppUpdate.fromJson(Map<String, dynamic> json) => AppUpdate(
        versionCode: (json['versionCode'] as num?)?.toInt() ?? 0,
        versionName: (json['versionName'] ?? '').toString(),
        url: (json['url'] ?? '').toString(),
        notes: (json['notes'] ?? '').toString(),
      );
}

/// Установленная версия (Android — из PackageInfo, прочие платформы — 0/dev).
class InstalledVersion {
  const InstalledVersion({
    required this.versionCode,
    required this.versionName,
  });

  final int versionCode;
  final String versionName;
}

/// In-app обновления (Android, без Google Play):
/// 1. GET `$kPocketBaseUrl/update.json` — сравнение versionCode с установленным;
/// 2. скачивание APK в кэш (с прогрессом);
/// 3. передача системному установщику через MethodChannel (FileProvider URI).
class UpdateService {
  static const _channel = MethodChannel('meshcall/update');

  static Future<InstalledVersion> installed() async {
    if (!Platform.isAndroid) {
      return const InstalledVersion(versionCode: 0, versionName: 'dev');
    }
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

  /// null — уже последняя версия, иначе — доступное обновление.
  static Future<AppUpdate?> check() async {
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
    if (update.versionCode <= current.versionCode || update.url.isEmpty) {
      return null;
    }
    return update;
  }

  /// Скачивание APK в кэш; onProgress — 0..1, байт, всего (-1 если неизвестно).
  static Future<File> download(
    AppUpdate update, {
    void Function(double progress, int downloaded, int total)? onProgress,
  }) async {
    final dir = await getTemporaryDirectory();
    final updatesDir = Directory('${dir.path}/updates');
    if (!updatesDir.existsSync()) {
      updatesDir.createSync(recursive: true);
    }
    final file = File('${updatesDir.path}/meshcall2-${update.versionCode}.apk');

    final client = http.Client();
    try {
      final resp = await client
          .send(http.Request('GET', Uri.parse(update.url)))
          .timeout(const Duration(seconds: 30));
      if (resp.statusCode != 200) {
        throw StateError('APK: HTTP ${resp.statusCode}');
      }
      final total = resp.contentLength ?? -1;
      var downloaded = 0;
      final sink = file.openWrite();
      try {
        await for (final chunk in resp.stream) {
          sink.add(chunk);
          downloaded += chunk.length;
          onProgress?.call(total > 0 ? downloaded / total : 0, downloaded, total);
        }
      } finally {
        await sink.close();
      }
      return file;
    } finally {
      client.close();
    }
  }

  /// Передача APK системному установщику (только Android).
  static Future<void> install(File apk) async {
    if (!Platform.isAndroid) return;
    await _channel.invokeMethod<bool>('installApk', {'path': apk.path});
  }
}