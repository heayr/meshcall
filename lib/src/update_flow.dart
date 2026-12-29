import 'dart:io';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';

import 'update_service.dart';

/// Общий поток in-app обновления (Android и desktop): проверка → диалог
/// «Новая версия» → скачивание с прогрессом → установка (на Android —
/// системный установщик APK, на desktop — замена файлов и перезапуск).
/// Используется и из настроек, и с экрана входа (где пользователь не может
/// добраться до настроек без входа).
///
/// Возвращает true, если установка была запущена (и не отменена).
Future<bool> checkAndUpdate(BuildContext context) async {
  final messenger = ScaffoldMessenger.of(context);
  messenger.showSnackBar(
    const SnackBar(content: Text('Проверяю обновления…')),
  );
  try {
    final update = await UpdateService.check();
    if (!context.mounted) return false;
    if (update == null) {
      final current = await UpdateService.installed();
      messenger.showSnackBar(
        SnackBar(
          content: Text('У вас последняя версия (${current.versionName})'),
        ),
      );
      return false;
    }
    return await _promptAndUpdate(context, update);
  } catch (e) {
    messenger.showSnackBar(
      SnackBar(content: Text('Не удалось проверить обновления: $e')),
    );
    return false;
  }
}

/// Обновления поддерживаются на Android и desktop (Linux/Windows/macOS).
/// На iOS обновления только через App Store / TestFlight — там нет смысла.
/// На web (`kIsWeb`) `Platform.*` бросает UnsupportedOperation, поэтому
/// сначала проверяем kIsWeb: PWA обновляется сам через service worker.
bool get updateSupported {
  if (kIsWeb) return false;
  return Platform.isAndroid ||
      Platform.isLinux ||
      Platform.isWindows ||
      Platform.isMacOS;
}

/// Автопроверка при открытии экрана (Android и desktop). Тихая: если обновление
/// доступно — показывает диалог, иначе ничего не делает; ошибки глотает,
/// чтобы не мешать входу/регистрации. Показывает диалог не чаще раза за
/// запуск приложения (после «Не сейчас» не навязывает).
bool _autoPromptShown = false;

Future<void> maybeAutoUpdate(BuildContext context) async {
  if (!updateSupported || _autoPromptShown) return;
  try {
    final update = await UpdateService.check();
    if (update == null || !context.mounted) return;
    _autoPromptShown = true;
    await _promptAndUpdate(context, update);
  } catch (_) {
    // Тихо: автопроверка не должна блокировать вход.
  }
}

Future<bool> _promptAndUpdate(BuildContext context, AppUpdate update) async {
  final install = await showDialog<bool>(
    context: context,
    builder: (dialogContext) => AlertDialog(
      title: Text('Новая версия ${update.versionName}'),
      content: Text(
        update.notes.isNotEmpty ? update.notes : 'Доступно обновление приложения.',
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(dialogContext).pop(false),
          child: const Text('Не сейчас'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(dialogContext).pop(true),
          child: const Text('Установить'),
        ),
      ],
    ),
  );
  if (install != true || !context.mounted) return false;
  await _downloadAndInstall(context, update);
  return true;
}

Future<void> _downloadAndInstall(BuildContext context, AppUpdate update) async {
  StateSetter? setProgress;
  var progress = 0.0;
  var downloaded = 0;
  var total = -1;

  final dialog = showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (dialogContext) => StatefulBuilder(
      builder: (context, setState) {
        setProgress = setState;
        return AlertDialog(
          title: const Text('Загрузка обновления'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              LinearProgressIndicator(value: total > 0 ? progress : null),
              const SizedBox(height: 8),
              Text(
                total > 0
                    ? '${(progress * 100).round()}% — '
                        '${(downloaded / 1048576).toStringAsFixed(1)} из '
                        '${(total / 1048576).toStringAsFixed(1)} МБ'
                    : '${(downloaded / 1048576).toStringAsFixed(1)} МБ',
              ),
            ],
          ),
        );
      },
    ),
  );

  try {
    final url = update.downloadUrl();
    if (url == null) {
      if (context.mounted) Navigator.of(context).pop();
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Для вашей платформы нет обновления на сервере'),
          ),
        );
      }
      await dialog;
      return;
    }
    final file = await UpdateService.download(
      url,
      onProgress: (p, d, t) {
        progress = p;
        downloaded = d;
        total = t;
        setProgress?.call(() {});
      },
    );
    if (context.mounted) Navigator.of(context).pop(); // закрыть прогресс-диалог
    await UpdateService.install(file);
  } catch (e) {
    if (context.mounted) Navigator.of(context).pop();
    if (context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Не удалось скачать обновление: $e')),
      );
    }
  }
  await dialog;
}