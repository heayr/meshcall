import 'dart:async';
import 'dart:io' show File;

import 'package:audioplayers/audioplayers.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:image_picker/image_picker.dart';
import 'package:livekit_client/livekit_client.dart' show Hardware, MediaDevice;
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../calls_provider.dart';
import '../media_settings.dart';
import '../models.dart';
import '../pb.dart';
import '../sound_settings.dart';
import '../theme.dart';
import '../update_flow.dart';
import '../update_service.dart';
import '../widgets/avatar.dart';
import '../widgets/founder_badge.dart';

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
                            Row(
                              children: [
                                Flexible(
                                  child: Text(
                                    name.isEmpty ? (auth.username ?? '') : name,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: theme.textTheme.titleMedium,
                                  ),
                                ),
                                if (auth.isFounder) ...[
                                  const SizedBox(width: 8),
                                  FounderBadge(),
                                ],
                              ],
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
                        title: const Text('@никнейм'),
                        subtitle: Text(auth.username ?? ''),
                      ),
                      const Divider(height: 1, indent: 16, endIndent: 16),
                      ListTile(
                        leading: const Icon(Icons.palette_outlined),
                        title: const Text('Тема'),
                        subtitle: Text(switch (ref.watch(themeModeProvider)) {
                          ThemeMode.light => 'Светлая',
                          ThemeMode.dark => 'Тёмная',
                          ThemeMode.system => 'Системная',
                        }),
                        onTap: () => _pickTheme(context, ref),
                      ),
                      const Divider(height: 1, indent: 16, endIndent: 16),
                      ListTile(
                        leading: const Icon(Icons.videocam_outlined),
                        title: const Text('Камера и звук'),
                        subtitle: Text(_mediaSubtitle(ref)),
                        onTap: () => _openMediaSettings(context, ref),
                      ),
                      const Divider(height: 1, indent: 16, endIndent: 16),
                      ListTile(
                        leading: const Icon(Icons.volume_up_outlined),
                        title: const Text('Звуки'),
                        subtitle: Text(_soundSubtitle(ref)),
                        onTap: () => _openSoundSettings(context, ref),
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
                              v == null
                                  ? 'Meshcall'
                                  : 'Meshcall ${v.versionName}',
                            );
                          },
                        ),
                      ),
                      // In-app обновления — Android (APK + системный установщик)
                      // и desktop (архив + замена файлов + перезапуск).
                      if (updateSupported) ...[
                        const Divider(height: 1, indent: 16, endIndent: 16),
                        const _UpdateTile(),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: 24),
                // Панель основателя — только для аккаунта основателя.
                if (auth.isFounder) ...[
                  Card(
                    child: ListTile(
                      leading: const Icon(Icons.admin_panel_settings_outlined),
                      title: const Text('Панель основателя'),
                      subtitle: const Text(
                        'Заявки на регистрацию и право приглашать',
                      ),
                      onTap: () => context.push('/founder'),
                    ),
                  ),
                  const SizedBox(height: 24),
                ],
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

  /// Подпись тайла «Камера и звук» — сводка текущих настроек.
  String _mediaSubtitle(WidgetRef ref) {
    final ms = ref.watch(mediaSettingsProvider);
    final parts = <String>[
      if (ms.startWithCameraOff) 'камера: выкл. при старте',
      if (ms.startWithMicOff) 'микрофон: выкл. при старте',
    ];
    return parts.isEmpty ? 'Устройства и состояние при старте звонка' : parts.join(', ');
  }

  /// Открыть настройки камеры/звука.
  Future<void> _openMediaSettings(BuildContext context, WidgetRef ref) async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const _MediaSettingsSheet(),
    );
  }

  /// Подпись тайла «Звуки» — сводка выбранных звуков и тихих часов.
  String _soundSubtitle(WidgetRef ref) {
    final ss = ref.watch(soundSettingsProvider);
    String label(String id) {
      for (final o in kSoundOptions) {
        if (o.id == id) return o.label;
      }
      return id;
    }

    final parts = <String>[
      'звонок: ${label(ss.ringtone)}',
      if (ss.quietEnabled)
        'тихо ${SoundSettings.formatMinutes(ss.quietFromMinutes)}–'
            '${SoundSettings.formatMinutes(ss.quietToMinutes)}',
    ];
    return parts.join(', ');
  }

  /// Открыть настройки звуков и расписания тихих часов.
  Future<void> _openSoundSettings(BuildContext context, WidgetRef ref) async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const _SoundSettingsSheet(),
    );
  }

  /// Применить тему и закрыть меню.
  Future<void> _pickTheme(BuildContext context, WidgetRef ref) async {
    final current = ref.read(themeModeProvider);
    final picked = await showModalBottomSheet<ThemeMode>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final (mode, label) in const [
              (ThemeMode.system, 'Системная'),
              (ThemeMode.light, 'Светлая'),
              (ThemeMode.dark, 'Тёмная'),
            ])
              ListTile(
                leading: Icon(
                  mode == current
                      ? Icons.radio_button_checked
                      : Icons.radio_button_off,
                ),
                title: Text(label),
                onTap: () => Navigator.of(ctx).pop(mode),
              ),
          ],
        ),
      ),
    );
    if (picked == null) return;
    await ref.read(themeModeProvider.notifier).select(picked);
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
        setState(
          () => _error = 'Выбор изображений недоступен на этом устройстве',
        );
      }
    } finally {
      if (mounted) setState(() => _avatarBusy = false);
    }
  }

  Future<void> _save() async {
    final phoneError = validatePhone(_phone.text);
    if (phoneError != null) {
      setState(() => _error = phoneError);
      return;
    }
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
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2.5,
                                  ),
                                ),
                              )
                            : Avatar(
                                name: name.isEmpty
                                    ? (auth.username ?? '')
                                    : name,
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
                validator: validatePhone,
              ),
              const SizedBox(height: 16),
              ListTile(
                contentPadding: EdgeInsets.zero,
                leading: Icon(
                  Icons.person_outline,
                  color: theme.colorScheme.onSurfaceVariant,
                ),
                title: Text('@${auth.username ?? ''}'),
                subtitle: const Text('Никнейм — изменить нельзя'),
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

/// Настройки камеры и звука для звонков: выбор устройств + состояние при старте.
class _MediaSettingsSheet extends ConsumerStatefulWidget {
  const _MediaSettingsSheet();

  @override
  ConsumerState<_MediaSettingsSheet> createState() => _MediaSettingsSheetState();
}

class _MediaSettingsSheetState extends ConsumerState<_MediaSettingsSheet> {
  List<MediaDevice>? _mics;
  List<MediaDevice>? _cams;
  List<MediaDevice>? _speakers;

  @override
  void initState() {
    super.initState();
    _loadDevices();
  }

  Future<void> _loadDevices() async {
    try {
      final results = await (Hardware.instance.audioInputs(),
          Hardware.instance.videoInputs(),
          Hardware.instance.audioOutputs()).wait;
      if (!mounted) return;
      setState(() {
        _mics = results.$1;
        _cams = results.$2;
        _speakers = results.$3;
      });
    } catch (_) {
      // Устройства не перечислились — показываем только переключатели.
    }
  }

  /// Подпись устройства: label либо «< kind> N» (на Android без разрешения
  /// label пустой, но deviceId рабочий).
  static String _label(MediaDevice d, String kind, int index) =>
      d.label.isNotEmpty ? d.label : '$kind ${index + 1}';

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final ms = ref.watch(mediaSettingsProvider);

    Widget dropdown({
      required String label,
      required List<MediaDevice>? devices,
      required String? selectedId,
      required ValueChanged<String?> onChanged,
      required String kind,
    }) {
      var index = 0;
      return Column(
        crossAxisAlignment: .start,
        children: [
          Text(label, style: theme.textTheme.titleSmall),
          const SizedBox(height: 6),
          DropdownButtonFormField<String?>(
            initialValue: selectedId,
            isExpanded: true,
            decoration: InputDecoration(
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(10),
              ),
              contentPadding: const EdgeInsets.symmetric(horizontal: 12),
            ),
            items: [
              DropdownMenuItem<String?>(
                value: null,
                child: Text('По умолчанию ($kind)'),
              ),
              for (final d in devices ?? const <MediaDevice>[])
                DropdownMenuItem<String?>(
                  value: d.deviceId,
                  child: Text(_label(d, kind, index++), overflow: TextOverflow.ellipsis),
                ),
            ],
            onChanged: onChanged,
          ),
        ],
      );
    }

    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 16, 24, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: .stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text('Камера и звук', style: theme.textTheme.titleLarge),
                ),
                IconButton(
                  icon: const Icon(Icons.close_rounded),
                  tooltip: 'Закрыть',
                  onPressed: () => Navigator.of(context).pop(),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              'Устройства применяются к следующему звонку. Качество видео — сразу.',
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
            const SizedBox(height: 16),
            if (_mics == null)
              const Padding(
                padding: EdgeInsets.all(16),
                child: Center(child: CircularProgressIndicator()),
              )
            else ...[
              dropdown(
                label: 'Микрофон',
                devices: _mics,
                selectedId: ms.micDeviceId,
                kind: 'микрофон',
                onChanged: (v) => ref.read(mediaSettingsProvider.notifier).setMicDevice(v),
              ),
              const SizedBox(height: 14),
              dropdown(
                label: 'Камера',
                devices: _cams,
                selectedId: ms.cameraDeviceId,
                kind: 'камера',
                onChanged: (v) => ref.read(mediaSettingsProvider.notifier).setCameraDevice(v),
              ),
              const SizedBox(height: 14),
              dropdown(
                label: 'Динамик / вывод звука',
                devices: _speakers,
                selectedId: ms.speakerDeviceId,
                kind: 'динамик',
                onChanged: (v) => ref.read(mediaSettingsProvider.notifier).setSpeakerDevice(v),
              ),
              const SizedBox(height: 14),
              // Качество видео: применяется сразу к активному звонку.
              Column(
                crossAxisAlignment: .start,
                children: [
                  Text('Качество видео', style: theme.textTheme.titleSmall),
                  const SizedBox(height: 6),
                  DropdownButtonFormField<String>(
                    initialValue: ms.videoQuality,
                    isExpanded: true,
                    decoration: InputDecoration(
                      border: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(10),
                      ),
                      contentPadding: const EdgeInsets.symmetric(horizontal: 12),
                    ),
                    items: [
                      for (final q in kVideoQualities)
                        DropdownMenuItem<String>(
                          value: q,
                          child: Text(q),
                        ),
                    ],
                    onChanged: (v) {
                      if (v == null || v == ms.videoQuality) return;
                      ref.read(mediaSettingsProvider.notifier).setVideoQuality(v);
                      // Активный звонок перепубликуем сразу.
                      unawaited(ref.read(callsProvider.notifier).applyVideoQuality());
                    },
                  ),
                ],
              ),
              const SizedBox(height: 14),
              Text(
                'Выберите наушники/гарнитуру здесь явно: приложение передаёт '
                'устройство в WebRTC напрямую, и оно имеет приоритет над '
                'устройством по умолчанию Windows.',
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
            const Divider(height: 32),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Начинать звонок с выключенной камерой'),
              value: ms.startWithCameraOff,
              onChanged: (v) =>
                  ref.read(mediaSettingsProvider.notifier).setStartWithCameraOff(v),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Начинать звонок с выключенным микрофоном'),
              value: ms.startWithMicOff,
              onChanged: (v) =>
                  ref.read(mediaSettingsProvider.notifier).setStartWithMicOff(v),
            ),
          ],
        ),
      ),
    );
  }
}

/// Настройки звуков: рингтон входящего вызова, звук уведомления о сообщении
/// и расписание тихих часов (уведомления без звука в интервал).
class _SoundSettingsSheet extends ConsumerStatefulWidget {
  const _SoundSettingsSheet();

  @override
  ConsumerState<_SoundSettingsSheet> createState() => _SoundSettingsSheetState();
}

class _SoundSettingsSheetState extends ConsumerState<_SoundSettingsSheet> {
  final AudioPlayer _preview = AudioPlayer();

  @override
  void dispose() {
    unawaited(_preview.dispose());
    super.dispose();
  }

  /// Прослушать выбранный звук (файлы лежат в assets/sounds).
  Future<void> _previewSound(String id) async {
    try {
      await _preview.stop();
      await _preview.play(AssetSource('sounds/$id.wav'));
    } catch (_) {
      // Прослушивание недоступно — не критично.
    }
  }

  /// Выбрать время начала/конца тихих часов.
  Future<void> _pickTime({required bool isFrom}) async {
    final ss = ref.read(soundSettingsProvider);
    final current = isFrom ? ss.quietFromMinutes : ss.quietToMinutes;
    final picked = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(hour: current ~/ 60, minute: current % 60),
    );
    if (picked == null) return;
    final minutes = picked.hour * 60 + picked.minute;
    final notifier = ref.read(soundSettingsProvider.notifier);
    if (isFrom) {
      await notifier.setQuietRange(minutes, ss.quietToMinutes);
    } else {
      await notifier.setQuietRange(ss.quietFromMinutes, minutes);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final ss = ref.watch(soundSettingsProvider);

    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 16, 24, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: .stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text('Звуки', style: theme.textTheme.titleLarge),
                ),
                IconButton(
                  icon: const Icon(Icons.close_rounded),
                  tooltip: 'Закрыть',
                  onPressed: () => Navigator.of(context).pop(),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              'Настройки применяются сразу.',
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
            const SizedBox(height: 16),
            // Рингтон входящего вызова.
            Column(
              crossAxisAlignment: .start,
              children: [
                Text('Входящий звонок', style: theme.textTheme.titleSmall),
                const SizedBox(height: 6),
                DropdownButtonFormField<String>(
                  initialValue: ss.ringtone,
                  isExpanded: true,
                  decoration: InputDecoration(
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(10),
                    ),
                    contentPadding: const EdgeInsets.symmetric(horizontal: 12),
                  ),
                  items: [
                    for (final o in kSoundOptions)
                      DropdownMenuItem<String>(
                        value: o.id,
                        child: Text(o.label),
                      ),
                  ],
                  onChanged: (v) {
                    if (v == null || v == ss.ringtone) return;
                    ref.read(soundSettingsProvider.notifier).setRingtone(v);
                    _previewSound(v);
                  },
                ),
              ],
            ),
            const SizedBox(height: 14),
            // Звук уведомления о сообщении (null — системный по умолчанию).
            Column(
              crossAxisAlignment: .start,
              children: [
                Text('Уведомление о сообщении', style: theme.textTheme.titleSmall),
                const SizedBox(height: 6),
                DropdownButtonFormField<String?>(
                  initialValue: ss.notifySound,
                  isExpanded: true,
                  decoration: InputDecoration(
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(10),
                    ),
                    contentPadding: const EdgeInsets.symmetric(horizontal: 12),
                  ),
                  items: [
                    const DropdownMenuItem<String?>(
                      value: null,
                      child: Text('Системный по умолчанию'),
                    ),
                    for (final o in kSoundOptions)
                      DropdownMenuItem<String?>(
                        value: o.id,
                        child: Text(o.label),
                      ),
                  ],
                  onChanged: (v) {
                    ref.read(soundSettingsProvider.notifier).setNotifySound(v);
                    if (v != null) _previewSound(v);
                  },
                ),
              ],
            ),
            const Divider(height: 32),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Тихие часы по расписанию'),
              subtitle: const Text(
                'Уведомления приходят без звука в выбранный интервал',
              ),
              value: ss.quietEnabled,
              onChanged: (v) =>
                  ref.read(soundSettingsProvider.notifier).setQuietEnabled(v),
            ),
            if (ss.quietEnabled) ...[
              const SizedBox(height: 8),
              ListTile(
                contentPadding: EdgeInsets.zero,
                leading: const Icon(Icons.schedule),
                title: Text('С ${SoundSettings.formatMinutes(ss.quietFromMinutes)}'),
                trailing: const Icon(Icons.edit_outlined),
                onTap: () => _pickTime(isFrom: true),
              ),
              ListTile(
                contentPadding: EdgeInsets.zero,
                leading: const Icon(Icons.schedule),
                title: Text('До ${SoundSettings.formatMinutes(ss.quietToMinutes)}'),
                trailing: const Icon(Icons.edit_outlined),
                onTap: () => _pickTime(isFrom: false),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// Тайл «Проверить обновления» (Android + desktop):
/// проверка → диалог «Новая версия» → скачивание с прогрессом → установка.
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
          subtitle: Text(
            version != null
                ? 'Текущая версия ${version.versionName}'
                : 'Проверка…',
          ),
          onTap: () => _check(context),
        );
      },
    );
  }

  Future<void> _check(BuildContext context) async {
    await checkAndUpdate(context);
  }
}
