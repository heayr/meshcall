import 'dart:async';
import 'dart:io' show Directory, File, Platform;

import 'package:audioplayers/audioplayers.dart';
import 'package:flutter/foundation.dart'
    show TargetPlatform, defaultTargetPlatform, kIsWeb;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';
import 'package:record/record.dart';

import '../auth_controller.dart';
import '../calls_provider.dart';
import '../censorship.dart';
import '../chats_provider.dart';
import '../local_aliases.dart';
import '../models.dart';
import '../pb.dart';
import '../voice_provider.dart';
import '../widgets/avatar.dart';
import '../widgets/founder_badge.dart';
import '../widgets/voice_mini_panel.dart';
import 'user_picker.dart';

/// Экран чата: сообщения (свои справа), поле ввода, отправка.
/// ListView(reverse: true) — новые сообщения автоматически у низа.
/// [showBack]: true — полноэкранный режим (телефон, кнопка «назад»);
/// false — правая панель 2-панельного десктоп-режима.
class ChatScreen extends ConsumerStatefulWidget {
  const ChatScreen({super.key, required this.chatId, this.showBack = true});

  final String chatId;
  final bool showBack;

  @override
  ConsumerState<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends ConsumerState<ChatScreen> {
  final _input = TextEditingController();
  bool _hasText = false;
  final _scroll = ScrollController();

  // --- Голосовые сообщения -------------------------------------------------
  final AudioRecorder _recorder = AudioRecorder();
  final AudioPlayer _voicePlayer = AudioPlayer();
  bool _recording = false;
  int _recSec = 0;
  Timer? _recTimer;

  /// Id сообщения, которое сейчас проигрывается или на паузе.
  String? _playingId;

  /// Прогресс текущей проигрываемой записи (0..1) и её длительность в с.
  double _playFrac = 0;
  int _playDurSec = 0;
  StreamSubscription<void>? _completeSub;
  StreamSubscription<Duration>? _positionSub;
  StreamSubscription<Duration>? _durationSub;

  @override
  void initState() {
    super.initState();
    // Догрузка старых сообщений при прокрутке к верху (reverse-список:
    // maxScrollExtent — самые старые из загруженных).
    _scroll.addListener(() {
      if (!mounted || !_scroll.hasClients) return;
      final pos = _scroll.position;
      if (pos.pixels >= pos.maxScrollExtent - 240) {
        ref.read(messagesProvider(widget.chatId).notifier).loadMore();
      }
    });
    _completeSub = _voicePlayer.onPlayerComplete.listen((_) {
      if (!mounted) return;
      setState(() {
        _playingId = null;
        _playFrac = 0;
      });
    });
    _positionSub = _voicePlayer.onPositionChanged.listen((pos) {
      if (!mounted || _playingId == null || _playDurSec <= 0) return;
      setState(() {
        _playFrac = (pos.inMilliseconds / 1000 / _playDurSec).clamp(0.0, 1.0);
      });
    });
    _durationSub = _voicePlayer.onDurationChanged.listen((dur) {
      if (!mounted || dur.inSeconds <= 0) return;
      setState(() => _playDurSec = dur.inSeconds);
    });
  }

  @override
  void dispose() {
    _recTimer?.cancel();
    _completeSub?.cancel();
    _positionSub?.cancel();
    _durationSub?.cancel();
    _recorder.dispose();
    _voicePlayer.dispose();
    _input.dispose();
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final text = _input.text.trim();
    if (text.isEmpty) return;
    _input.clear();
    setState(() => _hasText = false);
    try {
      await ref.read(messagesProvider(widget.chatId).notifier).send(text);
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось отправить сообщение')),
      );
    }
  }

  // --- Запись голосового ---------------------------------------------------

  /// Начало записи (удержание микрофона). Разрешение — только на Android:
  /// у permission_handler/record нет десктопных реализаций.
  Future<void> _startRecording() async {
    // Микрофон-запись только когда поля ввода без текста (иначе — «скролл»
    // по кнопке «отправить» не должен запускать запись).
    if (_recording || _hasText) return;
    if (defaultTargetPlatform == TargetPlatform.android) {
      try {
        final granted = await _recorder.hasPermission();
        if (!granted) {
          if (!mounted) return;
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(content: Text('Нет доступа к микрофону')),
          );
          return;
        }
      } catch (_) {
        // Запрос разрешения не удался — пробуем писать всё равно.
      }
    }
    try {
      // Постоянная директория: файл голосового переживает перезапуск —
      // недоставленное сообщение можно повторить и после рестарта.
      // На web path_provider не работает — record_web сам отдаёт blob URL,
      // поэтому путь не нужен (path пустой).
      final String path;
      if (kIsWeb) {
        path = '';
      } else {
        final docs = await getApplicationDocumentsDirectory();
        final voiceDir = Directory('${docs.path}${Platform.pathSeparator}voice');
        if (!await voiceDir.exists()) {
          await voiceDir.create(recursive: true);
        }
        final name = 'voice_${DateTime.now().millisecondsSinceEpoch}.m4a';
        path = '${voiceDir.path}${Platform.pathSeparator}$name';
      }
      await _recorder.start(
        const RecordConfig(
          encoder: AudioEncoder.aacLc,
          bitRate: 128000,
          numChannels: 1,
        ),
        path: path,
      );
      if (!mounted) return;
      setState(() {
        _recording = true;
        _recSec = 0;
      });
      _recTimer = Timer.periodic(const Duration(seconds: 1), (_) {
        if (!mounted) return;
        setState(() => _recSec++);
      });
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(const SnackBar(content: Text('Не удалось начать запись')));
    }
  }

  /// Конец записи (отпустили палец): отправляем, если запись ≥ 1 с.
  Future<void> _finishRecording() async {
    if (!_recording) return;
    _recTimer?.cancel();
    final sec = _recSec;
    setState(() => _recording = false);
    try {
      final path = await _recorder.stop();
      if (path == null || sec < 1) {
        // Слишком короткая — выбрасываем. На web это blob URL, удалять нечего.
        if (path != null && !kIsWeb) {
          try {
            await File(path).delete();
          } catch (_) {}
        }
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(content: Text('Запись слишком короткая')),
          );
        }
        return;
      }
      await ref
          .read(messagesProvider(widget.chatId).notifier)
          .sendVoice(filePath: path, seconds: sec);
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось отправить голосовое')),
      );
    }
  }

  /// Отмена записи (жест прерван — например, скроллом системы).
  Future<void> _cancelRecording() async {
    if (!_recording) return;
    _recTimer?.cancel();
    setState(() => _recording = false);
    try {
      await _recorder.cancel();
    } catch (_) {}
  }

  // --- Воспроизведение голосового -------------------------------------------

  /// Тап по пузырю: play/pause текущей записи или старт новой.
  Future<void> _toggleVoice(Message message) async {
    try {
      if (_playingId == message.id) {
        if (_voicePlayer.state == PlayerState.playing) {
          await _voicePlayer.pause();
        } else {
          await _voicePlayer.resume();
        }
        return;
      }
      final url = voiceFileUrl(
        ref.read(pocketBaseProvider),
        message.id,
        message.voiceFile,
      );
      await _voicePlayer.stop();
      if (message.localPath.isNotEmpty) {
        // Ещё не отправленное (или недоставленное) голосовое — играем файл.
        await _voicePlayer.play(DeviceFileSource(message.localPath));
      } else {
        await _voicePlayer.play(UrlSource(url));
      }
      if (!mounted) return;
      setState(() {
        _playingId = message.id;
        _playFrac = 0;
        _playDurSec = message.voiceSec;
      });
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(const SnackBar(content: Text('Не удалось воспроизвести')));
    }
  }

  /// Приглашение пользователей в чат (основатель / can_invite):
  /// мульти-выбор из списка пользователей, затем addMembers.
  Future<void> _inviteToChat(BuildContext context, Chat chat) async {
    final messenger = ScaffoldMessenger.of(context);
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => UserPickerSheet(
        title: 'Пригласить в чат',
        multiSelect: true,
        excludeIds: chat.memberIds.toSet(),
        onPickMulti: (users) async {
          final ok = await ref.read(chatsProvider.notifier).addMembers(
            chat.id,
            [for (final u in users) u.id],
          );
          if (!mounted) return;
          messenger.showSnackBar(
            SnackBar(
              content: Text(
                ok
                    ? 'Пользователи добавлены в чат'
                    : 'Не удалось добавить — проверьте связь с сервером',
              ),
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final myId = ref.read(pocketBaseProvider).authStore.record?.id ?? '';

    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    Chat? chat;
    for (final c in chats) {
      if (c.id == widget.chatId) {
        chat = c;
        break;
      }
    }
    final messagesAsync = ref.watch(messagesProvider(widget.chatId));

    // Собеседник для звонка: первый участник чата, кроме себя.
    String? calleeId;
    if (chat != null) {
      for (final id in chat.memberIds) {
        if (id != myId) {
          calleeId = id;
          break;
        }
      }
    }

    // Приглашение в чат: основатель, пользователь с can_invite или
    // владелец группы (создатель); пока участников меньше 250 (лимит сервера).
    final auth = ref.watch(authControllerProvider);
    final isChatOwner = chat != null && chat.ownerId.isNotEmpty && chat.ownerId == myId;
    final canInviteChat =
        (auth.isFounder || auth.canInvite || isChatOwner) &&
        chat != null &&
        chat.memberIds.length < 250;

    // Используем локальный псевдоним для 1-на-1 чатов
    final aliasesMap = ref.watch(localAliasesProvider);
    final displayTitle = chat != null && !chat.isGroup && chat.otherId.isNotEmpty
        ? (aliasesMap[chat.otherId] ?? chat.title)
        : chat?.title ?? '…';

    return Scaffold(
      // На Android 15 окно не ресайзится под клавиатуру; панель ввода
      // поднимаем вручную (см. _inputBar), поэтому авто-резайз отключаем.
      resizeToAvoidBottomInset: false,
      appBar: AppBar(
        // В 2-панельном режиме (showBack=false) авто-«назад» тоже убираем.
        automaticallyImplyLeading: widget.showBack,
        leading: widget.showBack
            ? IconButton(
                icon: const Icon(Icons.arrow_back_rounded),
                onPressed: () => context.pop(),
              )
            : null,
        actions: [
          if (canInviteChat)
            IconButton(
              icon: const Icon(Icons.person_add_alt_rounded),
              tooltip: 'Пригласить в чат',
              onPressed: () => _inviteToChat(context, chat!),
            ),
          if (chat != null)
            PopupMenuButton<String>(
              tooltip: 'Действия с чатом',
              onSelected: (action) => _onChatAction(context, chat!, action),
              itemBuilder: (_) => [
                if (chat!.isGroup)
                  const PopupMenuItem(
                    value: 'rename',
                    child: ListTile(
                      leading: Icon(Icons.edit_outlined),
                      title: Text('Переименовать'),
                    ),
                  ),
                if (chat.isGroup)
                  const PopupMenuItem(
                    value: 'leave',
                    child: ListTile(
                      leading: Icon(Icons.logout_rounded),
                      title: Text('Покинуть чат'),
                    ),
                  ),
                const PopupMenuItem(
                  value: 'delete',
                  child: ListTile(
                    leading: Icon(Icons.delete_outline_rounded),
                    title: Text('Удалить чат'),
                  ),
                ),
              ],
            ),
          IconButton(
            icon: const Icon(Icons.call_rounded),
            tooltip: 'Позвонить',
            onPressed: calleeId == null
                ? null
                : () {
                    final messenger = ScaffoldMessenger.of(context);
                    context.push('/call/${widget.chatId}');
                    ref
                        .read(callsProvider.notifier)
                        .startCall(widget.chatId, calleeId!)
                        .catchError((_) {
                          messenger.showSnackBar(
                            const SnackBar(
                              content: Text('Не удалось начать звонок'),
                            ),
                          );
                        });
                  },
          ),
        ],
        title: Row(
          children: [
            if (chat != null) ...[
              Avatar(
                name: displayTitle,
                radius: 18,
                imageUrl: avatarUrlFor(chat.otherId, chat.avatarFile),
              ),
              const SizedBox(width: 12),
            ],
            Expanded(
              child: Text(
                displayTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleMedium,
              ),
            ),
            // Галочка основателя видна всем в чатах с ним (1-на-1).
            if (chat != null &&
                !chat.isGroup &&
                isFounderId(chat.otherId)) ...[
              const SizedBox(width: 8),
              FounderBadge(),
            ],
          ],
        ),
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (chat != null && chat.isGroup)
              _voiceChannelsSection(context, chat),
            Expanded(
              child: messagesAsync.when(
                data: (msgs) {
                  final messages = msgs.messages;
                  if (messages.isEmpty) {
                    return Center(
                      child: Text(
                        'Сообщений пока нет',
                        style: theme.textTheme.bodyMedium?.copyWith(
                          color: theme.colorScheme.onSurfaceVariant,
                        ),
                      ),
                    );
                  }
                  final showLoader = msgs.hasMore || msgs.loadingMore;
                  return ListView.builder(
                    controller: _scroll,
                    reverse: true,
                    padding: const EdgeInsets.fromLTRB(12, 12, 12, 8),
                    itemCount: messages.length + (showLoader ? 1 : 0),
                    itemBuilder: (_, i) {
                      // Последний элемент reverse-списка — индикатор догрузки вверху.
                      if (i >= messages.length) {
                        return Padding(
                          padding: const EdgeInsets.symmetric(vertical: 8),
                          child: Center(
                            child: msgs.loadingMore
                                ? const SizedBox(
                                    width: 20,
                                    height: 20,
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2,
                                    ),
                                  )
                                : const SizedBox(height: 20),
                          ),
                        );
                      }
                      final message = messages[messages.length - 1 - i];
                      return _bubble(context, message, message.authorId == myId);
                    },
                  );
                },
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => Center(
                  child: Text(
                    'Не удалось загрузить сообщения',
                    style: theme.textTheme.bodyMedium?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ),
              ),
            ),
            if (widget.showBack) const VoiceMiniPanel(),
          ],
        ),
      ),
      bottomNavigationBar: _inputBar(theme),
    );
  }

  // --- Голосовые каналы группы (Discord-подобные) -------------------------

  bool _canManageVoice(Chat chat) {
    final auth = ref.watch(authControllerProvider);
    final myId = ref.read(pocketBaseProvider).authStore.record?.id ?? '';
    return auth.isFounder ||
        auth.canInvite ||
        (chat.ownerId.isNotEmpty && chat.ownerId == myId);
  }

  Widget _voiceChannelsSection(BuildContext context, Chat chat) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final channels = ref.watch(voiceChannelsForChatProvider(chat.id));
    final canManage = _canManageVoice(chat);
    if (channels.isEmpty && !canManage) return const SizedBox.shrink();
    final roomState = ref.watch(voiceRoomProvider);

    return Container(
      width: double.infinity,
      decoration: BoxDecoration(
        color: scheme.surfaceContainerLow,
        border: Border(bottom: BorderSide(color: scheme.outlineVariant)),
      ),
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.volume_up_rounded, size: 16, color: scheme.primary),
              const SizedBox(width: 6),
              Text(
                'Голосовые каналы',
                style: theme.textTheme.labelLarge?.copyWith(
                  color: scheme.onSurfaceVariant,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const Spacer(),
              if (canManage)
                TextButton.icon(
                  onPressed: () => _createVoiceChannel(chat),
                  icon: const Icon(Icons.add_rounded, size: 18),
                  label: const Text('Создать'),
                  style: TextButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 8),
                  ),
                ),
            ],
          ),
          if (channels.isEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 2),
              child: Text(
                'Создайте канал — участники группы смогут зайти и поговорить',
                style: theme.textTheme.bodySmall?.copyWith(
                  color: scheme.onSurfaceVariant,
                ),
              ),
            )
          else
            SizedBox(
              height: 58,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: channels.length,
                separatorBuilder: (_, _) => const SizedBox(width: 8),
                itemBuilder: (_, i) => _voiceChannelCard(
                  context,
                  chat,
                  channels[i],
                  canManage,
                  roomState,
                  theme,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _voiceChannelCard(
    BuildContext context,
    Chat chat,
    VoiceChannel channel,
    bool canManage,
    VoiceRoomState roomState,
    ThemeData theme,
  ) {
    final scheme = theme.colorScheme;
    final count = ref.watch(voiceParticipantsForChannelProvider(channel.id)).length;
    final joined =
        roomState.channelId == channel.id &&
        (roomState.connected || roomState.connecting);
    const green = Color(0xFF2E7D32);
    return Material(
      color: joined ? scheme.primaryContainer : scheme.surfaceContainerHighest,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: () => context.push('/voice/${channel.id}'),
        onLongPress: canManage
            ? () => _voiceChannelActions(context, chat, channel)
            : null,
        child: Container(
          width: 184,
          padding: const EdgeInsets.fromLTRB(10, 6, 2, 6),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: joined ? scheme.primary : scheme.outlineVariant,
            ),
          ),
          child: Row(
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  Icon(
                    Icons.volume_up_rounded,
                    size: 22,
                    color: count > 0 ? green : scheme.onSurfaceVariant,
                  ),
                  if (count > 0)
                    Positioned(
                      right: -3,
                      top: -2,
                      child: Container(
                        width: 9,
                        height: 9,
                        decoration: BoxDecoration(
                          color: const Color(0xFF30D158),
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: joined
                                ? scheme.primaryContainer
                                : scheme.surfaceContainerHighest,
                            width: 1.5,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Text(
                      channel.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.bodyMedium?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    Text(
                      joined
                          ? 'Вы в канале'
                          : (count > 0 ? '$count в канале' : 'Свободно'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.bodySmall?.copyWith(
                        color: joined
                            ? scheme.primary
                            : (count > 0 ? green : scheme.onSurfaceVariant),
                      ),
                    ),
                  ],
                ),
              ),
              if (canManage)
                SizedBox(
                  width: 30,
                  height: 38,
                  child: IconButton(
                    padding: EdgeInsets.zero,
                    iconSize: 18,
                    tooltip: 'Действия канала',
                    icon: Icon(
                      Icons.more_vert_rounded,
                      color: scheme.onSurfaceVariant,
                    ),
                    onPressed: () =>
                        _voiceChannelActions(context, chat, channel),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _voiceChannelActions(
    BuildContext context,
    Chat chat,
    VoiceChannel channel,
  ) async {
    final action = await showModalBottomSheet<String>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              leading: const Icon(Icons.edit_outlined),
              title: const Text('Переименовать'),
              onTap: () => Navigator.of(ctx).pop('rename'),
            ),
            ListTile(
              leading: const Icon(Icons.delete_outline_rounded),
              title: const Text('Удалить канал'),
              onTap: () => Navigator.of(ctx).pop('delete'),
            ),
          ],
        ),
      ),
    );
    if (!context.mounted || action == null) return;
    if (action == 'rename') {
      final name = await _channelNameDialog(
        title: 'Переименовать канал',
        initial: channel.name,
      );
      if (name == null || !context.mounted) return;
      final messenger = ScaffoldMessenger.of(context);
      final ok = await ref
          .read(voiceChannelsProvider.notifier)
          .rename(channel.id, name);
      if (!context.mounted) return;
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            ok ? 'Канал переименован' : 'Не удалось переименовать канал',
          ),
        ),
      );
    } else if (action == 'delete') {
      final del = await _confirm(
        context,
        title: 'Удалить голосовой канал?',
        text:
            'Канал исчезнет для всех участников группы, активный эфир будет завершён.',
        confirmLabel: 'Удалить',
      );
      if (del != true || !context.mounted) return;
      final messenger = ScaffoldMessenger.of(context);
      final ok = await ref
          .read(voiceChannelsProvider.notifier)
          .delete(channel.id);
      if (!context.mounted) return;
      messenger.showSnackBar(
        SnackBar(
          content: Text(ok ? 'Канал удалён' : 'Не удалось удалить канал'),
        ),
      );
    }
  }

  Future<void> _createVoiceChannel(Chat chat) async {
    final name = await _channelNameDialog(title: 'Новый голосовой канал');
    if (name == null || !mounted) return;
    final messenger = ScaffoldMessenger.of(context);
    try {
      await ref.read(voiceChannelsProvider.notifier).create(chat.id, name);
    } catch (_) {
      if (!mounted) return;
      messenger.showSnackBar(
        const SnackBar(content: Text('Не удалось создать канал')),
      );
    }
  }

  Future<String?> _channelNameDialog({
    required String title,
    String initial = '',
  }) async {
    final controller = TextEditingController(text: initial);
    final result = await showDialog<String>(
      context: context,
      builder: (ctx) {
        String? error;
        return StatefulBuilder(
          builder: (ctx, setDialogState) {
            void submit() {
              final name = controller.text.trim();
              if (name.isEmpty) {
                setDialogState(() => error = 'Введите название');
                return;
              }
              if (name.length > 40) {
                setDialogState(() => error = 'Не длиннее 40 символов');
                return;
              }
              if (Censorship.isForbidden(name)) {
                setDialogState(
                  () => error = 'Это название содержит запрещённое слово',
                );
                return;
              }
              Navigator.of(ctx).pop(name);
            }

            return AlertDialog(
              title: Text(title),
              content: TextField(
                controller: controller,
                autofocus: true,
                maxLength: 40,
                decoration: InputDecoration(
                  hintText: 'Название канала',
                  errorText: error,
                ),
                onSubmitted: (_) => submit(),
              ),
              actions: [
                TextButton(
                  onPressed: () => Navigator.of(ctx).pop(),
                  child: const Text('Отмена'),
                ),
                FilledButton(onPressed: submit, child: const Text('Сохранить')),
              ],
            );
          },
        );
      },
    );
    controller.dispose();
    return result;
  }

  /// Действия с чатом: переименовать / покинуть / удалить.
  Future<void> _onChatAction(
    BuildContext context,
    Chat chat,
    String action,
  ) async {
    final notifier = ref.read(chatsProvider.notifier);
    final messenger = ScaffoldMessenger.of(context);
    switch (action) {
      case 'rename':
        final controller = TextEditingController(text: chat.title);
        final name = await showDialog<String>(
          context: context,
          builder: (ctx) => AlertDialog(
            title: const Text('Переименовать чат'),
            content: TextField(
              controller: controller,
              autofocus: true,
              maxLength: 64,
              decoration: const InputDecoration(hintText: 'Название чата'),
              onSubmitted: (v) => Navigator.of(ctx).pop(v),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(),
                child: const Text('Отмена'),
              ),
              FilledButton(
                onPressed: () => Navigator.of(ctx).pop(controller.text),
                child: const Text('Сохранить'),
              ),
            ],
          ),
        );
        controller.dispose();
        if (name == null || !mounted) return;
        if (name.trim().isEmpty) {
          // Пустое имя — вернуть название по собеседнику (поле name = '').
          final ok = await notifier.renameChat(chat.id, '');
          if (!mounted) return;
          messenger.showSnackBar(
            SnackBar(
              content: Text(
                ok ? 'Название сброшено' : 'Не удалось переименовать чат',
              ),
            ),
          );
          return;
        }
        final error = validateChatName(name);
        if (error != null) {
          messenger.showSnackBar(SnackBar(content: Text(error)));
          return;
        }
        final ok = await notifier.renameChat(chat.id, name);
        if (!mounted) return;
        messenger.showSnackBar(
          SnackBar(
            content: Text(
              ok ? 'Чат переименован' : 'Не удалось переименовать чат',
            ),
          ),
        );
      case 'leave':
        final leave = await _confirm(
          context,
          title: 'Покинуть чат?',
          text: 'Вы больше не будете видеть сообщения этого чата.',
          confirmLabel: 'Покинуть',
        );
        if (leave != true || !mounted) return;
        final ok = await notifier.leaveChat(chat.id);
        if (!mounted) return;
        if (ok) {
          _closeAfterAction();
          messenger.showSnackBar(
            const SnackBar(content: Text('Вы вышли из чата')),
          );
        } else {
          messenger.showSnackBar(
            const SnackBar(content: Text('Не удалось выйти из чата')),
          );
        }
      case 'delete':
        final del = await _confirm(
          context,
          title: 'Удалить чат?',
          text: 'Чат и история сообщений удалятся для всех участников.',
          confirmLabel: 'Удалить',
        );
        if (del != true || !mounted) return;
        final ok = await notifier.deleteChat(chat.id);
        if (!mounted) return;
        if (ok) {
          _closeAfterAction();
          messenger.showSnackBar(const SnackBar(content: Text('Чат удалён')));
        } else {
          messenger.showSnackBar(
            const SnackBar(content: Text('Не удалось удалить чат')),
          );
        }
    }
  }

  Future<bool?> _confirm(
    BuildContext context, {
    required String title,
    required String text,
    required String confirmLabel,
  }) {
    return showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(title),
        content: Text(text),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Отмена'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
  }

  /// После выхода/удаления закрыть чат (на телефоне — назад, на десктопе —
  /// вернуться к списку).
  void _closeAfterAction() {
    if (!mounted) return;
    if (widget.showBack && context.canPop()) {
      context.pop();
    } else {
      context.go('/chats');
    }
  }

  /// Удаление своего сообщения (долгое нажатие → подтверждение).
  Future<void> _deleteMessage(Message message) async {
    final ok = await _confirm(
      context,
      title: 'Удалить сообщение?',
      text: 'Сообщение исчезнет у всех участников чата.',
      confirmLabel: 'Удалить',
    );
    if (ok != true || !mounted) return;
    final done = await ref
        .read(messagesProvider(widget.chatId).notifier)
        .deleteMessage(message);
    if (!mounted) return;
    if (!done) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось удалить сообщение')),
      );
    }
  }

  /// Пузырь сообщения: свои — справа (primary), чужие — слева.
  Widget _bubble(BuildContext context, Message message, bool mine) {
    if (message.isVoice) return _voiceBubble(message, mine);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    const radius = 18.0;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: GestureDetector(
        onLongPress: mine ? () => _deleteMessage(message) : null,
        child: Container(
          constraints: BoxConstraints(
            maxWidth: MediaQuery.of(context).size.width * 0.72,
          ),
          margin: const EdgeInsets.symmetric(vertical: 4),
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 9),
          decoration: BoxDecoration(
            color: mine ? scheme.primary : scheme.surfaceContainerHighest,
            borderRadius: BorderRadius.only(
              topLeft: const Radius.circular(radius),
              topRight: const Radius.circular(radius),
              bottomLeft: Radius.circular(mine ? radius : 6),
              bottomRight: Radius.circular(mine ? 6 : radius),
            ),
          ),
          child: Column(
            crossAxisAlignment: mine
                ? CrossAxisAlignment.end
                : CrossAxisAlignment.start,
            children: [
              Text(
                message.text,
                style: theme.textTheme.bodyLarge?.copyWith(
                  color: mine ? scheme.onPrimary : scheme.onSurface,
                ),
              ),
              const SizedBox(height: 2),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    formatMessageTime(message.createdAt),
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: mine
                          ? scheme.onPrimary.withValues(alpha: 0.7)
                          : scheme.onSurfaceVariant,
                    ),
                  ),
                  if (mine) ...[
                    const SizedBox(width: 4),
                    // ✓ — доставлено, ✓✓ — прочитано; ✕ — не дошло (тап = повтор).
                    if (message.failed)
                      _failedMark(message)
                    else
                      Icon(
                        message.read ? Icons.done_all : Icons.done,
                        size: 15,
                        color: scheme.onPrimary.withValues(alpha: 0.7),
                      ),
                  ],
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  /// Красный крестик у недоставленного сообщения; тап — повторить отправку.
  Widget _failedMark(Message message) {
    return Tooltip(
      message: 'Не отправлено. Нажмите, чтобы повторить',
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () =>
            ref.read(messagesProvider(widget.chatId).notifier).retry(message),
        child: const Padding(
          padding: EdgeInsets.symmetric(horizontal: 2),
          child: Icon(Icons.cancel_rounded, size: 16, color: Color(0xFFFFCDD2)),
        ),
      ),
    );
  }

  /// Пузырь голосового сообщения: play/pause, длительность, прогресс.
  Widget _voiceBubble(Message message, bool mine) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    const radius = 18.0;
    final playing =
        _playingId == message.id && _voicePlayer.state == PlayerState.playing;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: GestureDetector(
        onLongPress: mine ? () => _deleteMessage(message) : null,
        child: Container(
          constraints: BoxConstraints(
            maxWidth: MediaQuery.of(context).size.width * 0.72,
          ),
          margin: const EdgeInsets.symmetric(vertical: 4),
          padding: const EdgeInsets.fromLTRB(6, 6, 14, 8),
          decoration: BoxDecoration(
            color: mine ? scheme.primary : scheme.surfaceContainerHighest,
            borderRadius: BorderRadius.only(
              topLeft: const Radius.circular(radius),
              topRight: const Radius.circular(radius),
              bottomLeft: Radius.circular(mine ? radius : 6),
              bottomRight: Radius.circular(mine ? 6 : radius),
            ),
          ),
          child: Column(
            crossAxisAlignment: mine
                ? CrossAxisAlignment.end
                : CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  GestureDetector(
                    onTap: () => _toggleVoice(message),
                    child: SizedBox(
                      width: 44,
                      height: 44,
                      child: Icon(
                        playing
                            ? Icons.pause_rounded
                            : Icons.play_arrow_rounded,
                        size: 30,
                        color: mine ? scheme.onPrimary : scheme.primary,
                      ),
                    ),
                  ),
                  const SizedBox(width: 4),
                  Text(
                    formatVoiceDuration(message.voiceSec),
                    style: theme.textTheme.bodyMedium?.copyWith(
                      color: mine ? scheme.onPrimary : scheme.onSurface,
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 2),
              SizedBox(
                width: 150,
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(2),
                  child: LinearProgressIndicator(
                    value: _playingId == message.id ? _playFrac : 0,
                    minHeight: 3,
                    backgroundColor: (mine ? scheme.onPrimary : scheme.primary)
                        .withValues(alpha: 0.25),
                    valueColor: AlwaysStoppedAnimation(
                      mine ? scheme.onPrimary : scheme.primary,
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 2),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    formatMessageTime(message.createdAt),
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: mine
                          ? scheme.onPrimary.withValues(alpha: 0.7)
                          : scheme.onSurfaceVariant,
                    ),
                  ),
                  if (mine) ...[
                    const SizedBox(width: 4),
                    if (message.failed)
                      _failedMark(message)
                    else
                      Icon(
                        message.read ? Icons.done_all : Icons.done,
                        size: 15,
                        color: scheme.onPrimary.withValues(alpha: 0.7),
                      ),
                  ],
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  /// Поле ввода: до 5 строк; без текста — микрофон (удержание = голосовое).
  Widget _inputBar(ThemeData theme) {
    final scheme = theme.colorScheme;
    // Клавиатура не ресайзит окно — поднимаем панель на её высоту.
    final keyboard = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: keyboard),
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
        decoration: BoxDecoration(
          color: scheme.surface,
          border: Border(top: BorderSide(color: scheme.outlineVariant)),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Expanded(
              child: _recording
                  ? _recordingIndicator(theme)
                  : TextField(
                      controller: _input,
                      minLines: 1,
                      maxLines: 5,
                      textInputAction: TextInputAction.send,
                      onSubmitted: (_) => _send(),
                      onChanged: (value) {
                        final has = value.trim().isNotEmpty;
                        if (has != _hasText) setState(() => _hasText = has);
                      },
                      decoration: const InputDecoration(
                        hintText: 'Сообщение',
                        isDense: true,
                      ),
                    ),
            ),
            const SizedBox(width: 8),
            // GestureDetector остаётся в дереве и во время записи — иначе
            // состояние жеста теряется и отпускание пальца не засчитывается
            // как конец записи.
            GestureDetector(
              onLongPressStart: (_) => _startRecording(),
              onLongPressEnd: (_) => _finishRecording(),
              onLongPressCancel: _cancelRecording,
              child: _recording
                  ? _micButton(theme, active: true)
                  : (_hasText
                        ? IconButton(
                            icon: const Icon(Icons.send_rounded),
                            onPressed: _send,
                            tooltip: 'Отправить',
                          )
                        : _micButton(theme, active: false)),
            ),
          ],
        ),
      ),
    );
  }

  /// Кнопка микрофона: плоская иконка 48×48 без Tooltip/InkWell — иначе
  /// собственный recognizeр жеста дочернего виджета крадёт long-press у
  /// родительского GestureDetector и запись не начинается.
  Widget _micButton(ThemeData theme, {required bool active}) {
    final scheme = theme.colorScheme;
    return SizedBox(
      width: 48,
      height: 48,
      child: Center(
        child: Icon(
          Icons.mic_rounded,
          color: active ? scheme.error : scheme.onSurfaceVariant,
        ),
      ),
    );
  }

  /// Индикатор идущей записи: точка + счётчик секунд + подсказка.
  Widget _recordingIndicator(ThemeData theme) {
    final scheme = theme.colorScheme;
    return Row(
      children: [
        Icon(Icons.fiber_manual_record_rounded, size: 14, color: scheme.error),
        const SizedBox(width: 8),
        Text(
          'Запись… $_recSec с',
          style: theme.textTheme.bodyLarge?.copyWith(color: scheme.error),
        ),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            'отпусти — отправить',
            style: theme.textTheme.bodySmall?.copyWith(
              color: scheme.onSurfaceVariant,
            ),
          ),
        ),
      ],
    );
  }
}
