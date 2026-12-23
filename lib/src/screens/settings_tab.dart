import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../pb.dart';
import '../update_service.dart';
import '../widgets/avatar.dart';

/// Вкладка «Настройки»: профиль, информация, выход.
class SettingsTab extends ConsumerWidget {
  const SettingsTab({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final auth = ref.watch(authControllerProvider);
    final theme = Theme.of(context);

    // Отображаемое имя: профильное имя, иначе логин.
    final name = (auth.name != null && auth.name!.isNotEmpty)
        ? auth.name!
        : (auth.username ?? '');
    final phone = auth.phone ?? '';

    return SafeArea(
      child: Column(
        crossAxisAlignment: .start,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
            child: Text('Настройки', style: theme.textTheme.headlineMedium),
          ),
          Expanded(
            child: ListView(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              children: [
                // Профиль: тап — редактирование имени/телефона/аватара.
                InkWell(
                  onTap: () => _editProfile(context, ref),
                  borderRadius: BorderRadius.circular(12),
                  child: Row(
                    spacing: 16,
                    children: [
                      Avatar(
                        name: name.isEmpty ? (auth.username ?? '') : name,
                        radius: 28,
                        imageUrl: avatarUrlFor(auth.id, auth.avatarFile),
                      ),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: .start,
                          spacing: 4,
                          children: [
                            Text(
                              name.isEmpty ? (auth.username ?? '') : name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleMedium,
                            ),
                            Text(
                              phone.isNotEmpty
                                  ? phone
                                  : 'Meshcall — разработка',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: theme.colorScheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                      Icon(
                        Icons.edit_outlined,
                        color: theme.colorScheme.onSurfaceVariant,
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 24),
                Card(
                  child: Column(
                    children: [
                      ListTile(
                        leading: const Icon(Icons.person_outline),
                        title: const Text('Логин'),
                        subtitle: Text(auth.username ?? ''),
                      ),
                      const Divider(height: 1, indent: 16, endIndent: 16),
                      ListTile(
                        leading: const Icon(Icons.palette_outlined),
                        title: const Text('Тема'),
                        subtitle: const Text('Системная (светлая/тёмная)'),
                      ),
                      const Divider(height: 1, indent: 16, endIndent: 16),
                      ListTile(
                        leading: const Icon(Icons.info_outline),
                        title: const Text('О приложении'),
                        // Реальная версия (Android — из PackageInfo, иначе «dev»).
                        subtitle: FutureBuilder<InstalledVersion>(
                          future: UpdateService.installed(),
                          builder: (context, snapshot) {
                            final v = snapshot.data;
                            return Text(
                              v == null ? 'Meshcall' : 'Meshcall ${v.versionName}',
                            );
                          },
                        ),
                      ),
                      // In-app обновления — только Android (APK с сервера + системный установщик).
                      if (Platform.isAndroid) ...[
                        const Divider(height: 1, indent: 16, endIndent: 16),
                        const _UpdateTile(),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: 24),
                OutlinedButton.icon(
                  onPressed: () =>
                      ref.read(authControllerProvider.notifier).logout(),
                  icon: const Icon(Icons.logout),
                  label: const Text('Выйти'),
                  style: OutlinedButton.styleFrom(
                    minimumSize: const Size.fromHeight(48),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  /// Bottom-sheet редактирования профиля. true — сохранено.
  Future<void> _editProfile(BuildContext context, WidgetRef ref) async {
    final saved = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const _EditProfileSheet(),
    );
    if (saved == true) {
      if (!context.mounted) return;
      ScaffoldMessenger.of(context)
          .showSnackBar(const SnackBar(content: Text('Профиль обновлён')));
    }
  }
}

/// Форма «Имя + Телефон» (логин — только чтение).
class _EditProfileSheet extends ConsumerStatefulWidget {
  const _EditProfileSheet();

  @override
  ConsumerState<_EditProfileSheet> createState() => _EditProfileSheetState();
}

class _EditProfileSheetState extends ConsumerState<_EditProfileSheet> {
  late final TextEditingController _name;
  late final TextEditingController _phone;
  bool _busy = false;
  bool _avatarBusy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    final auth = ref.read(authControllerProvider);
    _name = TextEditingController(text: auth.name ?? '');
    _phone = TextEditingController(text: auth.phone ?? '');
  }

  @override
  void dispose() {
    _name.dispose();
    _phone.dispose();
    super.dispose();
  }

  /// Выбор аватара: галерея/камера → загрузка на сервер.
  /// На desktop Linux image_picker не поддерживается — вежливое сообщение.
  Future<void> _pickAvatar() async {
    final source = await showModalBottomSheet<ImageSource>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              leading: const Icon(Icons.photo_library_outlined),
              title: const Text('Выбрать из галереи'),
              onTap: () => Navigator.of(ctx).pop(ImageSource.gallery),
            ),
            ListTile(
              leading: const Icon(Icons.photo_camera_outlined),
              title: const Text('Снять на камеру'),
              onTap: () => Navigator.of(ctx).pop(ImageSource.camera),
            ),
          ],
        ),
      ),
    );
    if (source == null) return;

    setState(() {
      _avatarBusy = true;
      _error = null;
    });
    try {
      final picked = await ImagePicker().pickImage(
        source: source,
        maxWidth: 1024,
        maxHeight: 1024,
        imageQuality: 85,
      );
      if (picked != null) {
        final ok = await ref
            .read(authControllerProvider.notifier)
            .uploadAvatar(File(picked.path));
        if (!ok) {
          if (mounted) {
            setState(() => _error = 'Не удалось загрузить аватар');
          }
        }
      }
    } catch (_) {
      if (mounted) {
        setState(() => _error = 'Выбор изображений недоступен на этом устройстве');
      }
    } finally {
      if (mounted) setState(() => _avatarBusy = false);
    }
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final ok = await ref
        .read(authControllerProvider.notifier)
        .updateProfile(name: _name.text, phone: _phone.text);
    if (!mounted) return;
    if (ok) {
      Navigator.of(context).pop(true);
    } else {
      setState(() {
        _busy = false;
        _error = 'Не удалось сохранить — проверьте связь с сервером';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final auth = ref.watch(authControllerProvider);
    final insets = MediaQuery.viewInsetsOf(context).bottom;
    final name = (auth.name != null && auth.name!.isNotEmpty)
        ? auth.name!
        : (auth.username ?? '');

    return AnimatedPadding(
      padding: EdgeInsets.only(bottom: insets),
      duration: const Duration(milliseconds: 100),
      curve: Curves.easeOut,
      child: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(24, 16, 24, 24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: .stretch,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text('Профиль', style: theme.textTheme.titleLarge),
                  ),
                  IconButton(
                    icon: const Icon(Icons.close_rounded),
                    tooltip: 'Закрыть',
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
              const SizedBox(height: 16),
              // Аватар: тап — выбор фото (галерея/камера).
              Row(
                children: [
                  InkWell(
                    onTap: _avatarBusy ? null : _pickAvatar,
                    child: Stack(
                      children: [
                        _avatarBusy
                            ? const SizedBox(
                                width: 64,
                                height: 64,
                                child: Center(
                                  child: CircularProgressIndicator(strokeWidth: 2.5),
                                ),
                              )
                            : Avatar(
                                name: name.isEmpty ? (auth.username ?? '') : name,
                                radius: 32,
                                imageUrl: avatarUrlFor(
                                  auth.id,
                                  auth.avatarFile,
                                ),
                              ),
                        if (!_avatarBusy)
                          Positioned(
                            right: 0,
                            bottom: 0,
                            child: Container(
                              padding: const EdgeInsets.all(4),
                              decoration: BoxDecoration(
                                color: theme.colorScheme.primary,
                                shape: BoxShape.circle,
                              ),
                              child: Icon(
                                Icons.photo_camera_outlined,
                                size: 14,
                                color: theme.colorScheme.onPrimary,
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(
                      'Аватар',
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: theme.colorScheme.onSurfaceVariant,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 16),
              TextFormField(
                controller: _name,
                textInputAction: TextInputAction.next,
                decoration: const InputDecoration(labelText: 'Имя'),
                validator: (v) {
                  if ((v ?? '').trim().isEmpty) return 'Введите имя';
                  return null;
                },
              ),
              const SizedBox(height: 16),
              TextFormField(
                controller: _phone,
                keyboardType: TextInputType.phone,
                textInputAction: TextInputAction.done,
                onFieldSubmitted: (_) => _busy ? null : _save(),
                decoration: const InputDecoration(
                  labelText: 'Телефон',
                  helperText: 'По номеру вас смогут найти в поиске',
                ),
              ),
              const SizedBox(height: 16),
              ListTile(
                contentPadding: EdgeInsets.zero,
                leading: Icon(
                  Icons.person_outline,
                  color: theme.colorScheme.onSurfaceVariant,
                ),
                title: Text(auth.username ?? ''),
                subtitle: const Text('Логин — изменить нельзя'),
                dense: true,
              ),
              if (_error != null) ...[
                const SizedBox(height: 8),
                Text(
                  _error!,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: theme.colorScheme.error,
                  ),
                ),
              ],
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _busy ? null : _save,
                child: _busy
                    ? const SizedBox(
                        width: 24,
                        height: 24,
                        child: CircularProgressIndicator(strokeWidth: 2.5),
                      )
                    : const Text('Сохранить'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Тайл «Проверить обновления» (только Android):
/// проверка → диалог «Новая версия» → скачивание с прогрессом → системный установщик.
class _UpdateTile extends StatefulWidget {
  const _UpdateTile();

  @override
  State<_UpdateTile> createState() => _UpdateTileState();
}

class _UpdateTileState extends State<_UpdateTile> {
  late final Future<InstalledVersion> _installed = UpdateService.installed();

  @override
  Widget build(BuildContext context) {
    return FutureBuilder<InstalledVersion>(
      future: _installed,
      builder: (context, snapshot) {
        final version = snapshot.data;
        return ListTile(
          leading: const Icon(Icons.system_update_alt),
          title: const Text('Проверить обновления'),
          subtitle: Text(version != null
              ? 'Текущая версия ${version.versionName}'
              : 'Проверка…'),
          onTap: () => _check(context),
        );
      },
    );
  }

  Future<void> _check(BuildContext context) async {
    final messenger = ScaffoldMessenger.of(context);
    messenger.showSnackBar(
      const SnackBar(content: Text('Проверяю обновления…')),
    );
    try {
      final update = await UpdateService.check();
      if (!context.mounted) return;
      if (update == null) {
        final current = await UpdateService.installed();
        messenger.showSnackBar(
          SnackBar(
            content: Text('У вас последняя версия (${current.versionName})'),
          ),
        );
        return;
      }
      await _showUpdateDialog(context, update);
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text('Не удалось проверить обновления: $e')),
      );
    }
  }

  Future<void> _showUpdateDialog(BuildContext context, AppUpdate update) async {
    final install = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text('Новая версия ${update.versionName}'),
        content: Text(update.notes.isNotEmpty
            ? update.notes
            : 'Доступно обновление приложения.'),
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
    if (install != true || !context.mounted) return;
    await _downloadAndInstall(context, update);
  }

  Future<void> _downloadAndInstall(
      BuildContext context, AppUpdate update) async {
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
              crossAxisAlignment: .start,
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
}
