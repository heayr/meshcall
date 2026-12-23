import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'update_service.dart';

/// Общий поток in-app обновления (Android): проверка → диалог «Новая версия»
/// → скачивание с прогрессом → системный установщик.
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

/// Автопроверка при открытии экрана (только Android). Тихая: если обновление
/// доступно — показывает диалог, иначе ничего не делает; ошибки глотает,
/// чтобы не мешать входу/регистрации. Показывает диалог не чаще раза за
/// запуск приложения (после «Не сейчас» не навязывает).
bool _autoPromptShown = false;

Future<void> maybeAutoUpdate(BuildContext context) async {
  if (!Platform.isAndroid || _autoPromptShown) return;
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
    final file = await UpdateService.download(
      update,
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