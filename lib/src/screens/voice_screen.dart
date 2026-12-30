import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart' as rtc;
import 'package:go_router/go_router.dart';
import 'package:livekit_client/livekit_client.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../chats_provider.dart';
import '../models.dart';
import '../voice_provider.dart';
import '../widgets/avatar.dart';

/// Экран голосового канала группы (Discord-подобный, упрощённый):
/// сетка участников (видео или аватар), демонстрация экрана, нижние
/// переключатели микрофона/камеры/экрана и «Выйти».
///
/// Назад / системный «назад» = свернуть в мини-панель: комната продолжает
/// работать, пока пользователь не выйдет явно (или владелец не завершит
/// канал для всех). Перед входом в канал активный звонок 1:1 завершается.
class VoiceScreen extends ConsumerStatefulWidget {
  const VoiceScreen({super.key, required this.channelId});

  final String channelId;

  @override
  ConsumerState<VoiceScreen> createState() => _VoiceScreenState();
}

class _VoiceScreenState extends ConsumerState<VoiceScreen> {
  static const _bg = Color(0xFF12161C);
  static const _card = Color(0xFF1C222B);
  static const _endRed = Color(0xFFE53935);
  static const _green = Color(0xFF30D158);

  Room? _watchedRoom;
  Timer? _ticker;
  bool _screenBusy = false;

  void _onRoomNotify() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _ticker?.cancel();
    _watchedRoom?.removeListener(_onRoomNotify);
    _watchedRoom = null;
    // НЕ выходим из комнаты: экран можно свернуть в мини-панель.
    super.dispose();
  }

  void _popSafely() {
    if (!mounted) return;
    if (context.canPop()) {
      context.pop();
    } else {
      context.go('/chats');
    }
  }

  void _ensureJoined() {
    if (!mounted) return;
    // Нижние экраны в стеке (если поверх открыт другой канал) не должны
    // перехватывать подключение.
    if (ModalRoute.of(context)?.isCurrent == false) return;
    final roomState = ref.read(voiceRoomProvider);
    if (roomState.channelId == widget.channelId &&
        (roomState.connected || roomState.connecting)) {
      return;
    }
    if (roomState.channelId == widget.channelId &&
        (roomState.error != null || roomState.ended)) {
      return;
    }
    final channels =
        ref.read(voiceChannelsProvider).value ?? const <VoiceChannel>[];
    for (final c in channels) {
      if (c.id == widget.channelId) {
        unawaited(ref.read(voiceRoomProvider.notifier).join(c));
        return;
      }
    }
  }

  Future<void> _leave() async {
    await ref.read(voiceRoomProvider.notifier).leave();
    _popSafely();
  }

  Future<void> _endForAll() async {
    final notifier = ref.read(voiceRoomProvider.notifier);
    final ok = await notifier.endForAll();
    if (!mounted) return;
    if (ok) {
      _popSafely();
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось завершить канал')),
      );
    }
  }

  Future<void> _toggleScreenShare() async {
    final notifier = ref.read(voiceRoomProvider.notifier);
    if (notifier.isScreenSharing) {
      await notifier.stopScreenShare();
      if (mounted) setState(() {});
      return;
    }
    if (_screenBusy) return;
    _screenBusy = true;
    try {
      bool ok = false;
      String? message;
      if (!kIsWeb && Platform.isAndroid) {
        ok = await notifier.startScreenShare();
        if (!ok) message = 'Не удалось начать демонстрацию экрана';
      } else if (!kIsWeb &&
          (Platform.isLinux || Platform.isWindows || Platform.isMacOS)) {
        // Свой выбор источника на material_ui: ScreenSelectDialog из
        // livekit_client использует flutter/material showDialog, который не
        // работает с material_ui-навигатором/локализациями (диалог молча
        // не появляется). Запрашиваем источники напрямую и показываем
        // SimpleDialog из material_ui.
        final sourceId = await _pickDesktopSource();
        if (sourceId == null) return;
        ok = await notifier.startScreenShare(sourceId: sourceId);
        if (!ok) message = 'Не удалось начать демонстрацию экрана';
      } else {
        message = 'Демонстрация экрана недоступна на этом устройстве';
      }
      if (!ok && message != null && mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(message)));
      }
    } finally {
      _screenBusy = false;
      if (mounted) setState(() {});
    }
  }

  /// Диалог выбора источника захвата на десктопе (material_ui). Возвращает
  /// id выбранного источника или null при отмене/ошибке.
  Future<String?> _pickDesktopSource() async {
    try {
      // На Linux/Wayland libwebrtc (flutter_webrtc 1.8.0) падает в
      // RTCDesktopMediaListImpl при запросе источников-окон: для типа Window
      // не выставляется флаг PipeWire, и CreateWindowCapturer возвращает null,
      // который вызывающий код не проверяет. Запрашиваем только экраны —
      // этот путь работает через xdg-desktop-portal/PipeWire.
      final isLinuxWayland =
          !kIsWeb &&
          Platform.isLinux &&
          (Platform.environment['XDG_SESSION_TYPE'] == 'wayland' ||
              (Platform.environment['WAYLAND_DISPLAY']?.isNotEmpty ?? false));
      final sourceTypes = isLinuxWayland
          ? [rtc.SourceType.Screen]
          : [rtc.SourceType.Screen, rtc.SourceType.Window];
      final sources = await rtc.desktopCapturer.getSources(types: sourceTypes);
      debugPrint(
        'voice: desktop sources ${sources.length} (wayland=$isLinuxWayland)',
      );
      if (sources.isEmpty) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(content: Text('Не найдено источников для показа')),
          );
        }
        return null;
      }
      if (!mounted) return null;
      // Группируем: экраны первыми, затем окна.
      final screens = sources.where((s) => s.type == rtc.SourceType.Screen);
      final windows = sources.where((s) => s.type == rtc.SourceType.Window);
      final ordered = [...screens, ...windows];
      return await showDialog<String>(
        context: context,
        builder: (ctx) => SimpleDialog(
          title: const Text('Чем поделиться?'),
          children: [
            for (final s in ordered)
              SimpleDialogOption(
                onPressed: () => Navigator.pop(ctx, s.id),
                child: Text(s.name.isEmpty ? 'Без названия' : s.name),
              ),
            SimpleDialogOption(
              onPressed: () => Navigator.pop(ctx, null),
              child: const Text('Отмена'),
            ),
          ],
        ),
      );
    } catch (e, st) {
      debugPrint('voice: _pickDesktopSource error $e');
      debugPrintStack(stackTrace: st, label: 'screen pick');
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Не удалось получить список экранов и окон'),
          ),
        );
      }
      return null;
    }
  }

  void _openScreenFullscreen(VideoTrack track, String title) {
    showDialog<void>(
      context: context,
      useSafeArea: false,
      barrierColor: Colors.black,
      builder: (ctx) => Scaffold(
        backgroundColor: Colors.black,
        appBar: AppBar(
          backgroundColor: Colors.black,
          foregroundColor: Colors.white,
          title: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(color: Colors.white, fontSize: 16),
          ),
        ),
        body: Center(
          child: InteractiveViewer(
            maxScale: 4,
            child: VideoTrackRenderer(track, fit: VideoViewFit.contain),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final roomState = ref.watch(voiceRoomProvider);
    final channelsAsync = ref.watch(voiceChannelsProvider);
    final channels = channelsAsync.value ?? const <VoiceChannel>[];
    VoiceChannel? channel;
    for (final c in channels) {
      if (c.id == widget.channelId) {
        channel = c;
        break;
      }
    }
    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    Chat? chat;
    if (channel != null) {
      for (final c in chats) {
        if (c.id == channel.chatId) {
          chat = c;
          break;
        }
      }
    }
    final myId = ref.read(pocketBaseProvider).authStore.record?.id ?? '';
    final auth = ref.watch(authControllerProvider);
    final canEndAll =
        chat != null &&
        roomState.connected &&
        roomState.channelId == widget.channelId &&
        ((chat.ownerId.isNotEmpty && chat.ownerId == myId) ||
            auth.isFounder ||
            auth.canInvite);

    // Ошибка входа или закрытие комнаты владельцем на этом же канале —
    // ничего не делаем (экран сам покажет статус). Если комната была
    // активна, а стала idle (например, вышли из мини-панели) — закрываемся.
    ref.listen(voiceRoomProvider, (prev, next) {
      if (prev == null) return;
      if (next.channelId != widget.channelId &&
          prev.channelId != widget.channelId) {
        return;
      }
      if (prev.active &&
          !next.active &&
          !next.connecting &&
          !next.ended &&
          next.error == null) {
        _popSafely();
      }
    });

    final sameChannel = roomState.channelId == widget.channelId;
    final connected = sameChannel && roomState.connected;
    final room = connected ? roomState.room : null;

    // Слушаем события комнаты (mute/unmute/говорящий/треки).
    if (room != null && _watchedRoom != room) {
      _watchedRoom?.removeListener(_onRoomNotify);
      _watchedRoom = room;
      room.addListener(_onRoomNotify);
    } else if (room == null && _watchedRoom != null) {
      _watchedRoom!.removeListener(_onRoomNotify);
      _watchedRoom = null;
    }

    // Тикер длительности, пока соединение установлено.
    if (connected && _ticker == null) {
      _ticker = Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted) setState(() {});
      });
    } else if (!connected && _ticker != null) {
      _ticker!.cancel();
      _ticker = null;
    }

    // Автоподключение, когда канал стал известен (в т.ч. после загрузки
    // списка каналов при открытии по пушу).
    if (channel != null && !connected && !(sameChannel && roomState.connecting)) {
      final errorHere = sameChannel && roomState.error != null;
      final endedHere = sameChannel && roomState.ended;
      if (!errorHere && !endedHere) {
        WidgetsBinding.instance.addPostFrameCallback((_) => _ensureJoined());
      }
    }

    final titleText = sameChannel && roomState.channelName.isNotEmpty
        ? roomState.channelName
        : (channel?.name ?? 'Голосовой канал');
    final chatName = chat?.title ?? '';

    return Scaffold(
      backgroundColor: _bg,
      appBar: AppBar(
        backgroundColor: _bg,
        elevation: 0,
        surfaceTintColor: Colors.transparent,
        foregroundColor: Colors.white,
        leading: IconButton(
          icon: const Icon(Icons.arrow_back_rounded),
          tooltip: 'Свернуть',
          onPressed: _popSafely,
        ),
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                const Icon(Icons.volume_up_rounded, size: 18, color: _green),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    titleText,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: Colors.white,
                      fontSize: 16,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ],
            ),
            Text(
              [
                if (chatName.isNotEmpty) chatName,
                if (connected) _elapsed(roomState.startedAt),
                if (connected) '${_countParticipants(room)} уч.',
              ].join(' · '),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(color: Colors.white70, fontSize: 12),
            ),
          ],
        ),
        actions: [
          if (canEndAll)
            PopupMenuButton<String>(
              tooltip: 'Действия канала',
              icon: const Icon(Icons.more_vert_rounded, color: Colors.white),
              onSelected: (action) async {
                if (action != 'end_all') return;
                final confirmed = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Завершить канал для всех?'),
                    content: const Text(
                      'Все участники будут отключены от голосового канала.',
                    ),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.of(ctx).pop(false),
                        child: const Text('Отмена'),
                      ),
                      FilledButton(
                        onPressed: () => Navigator.of(ctx).pop(true),
                        child: const Text('Завершить'),
                      ),
                    ],
                  ),
                );
                if (confirmed == true) await _endForAll();
              },
              itemBuilder: (_) => const [
                PopupMenuItem(
                  value: 'end_all',
                  child: ListTile(
                    leading: Icon(Icons.call_end_rounded),
                    title: Text('Завершить для всех'),
                    contentPadding: EdgeInsets.zero,
                  ),
                ),
              ],
            ),
        ],
      ),
      body: SafeArea(
        child: _body(
          theme: theme,
          channelsLoading: channelsAsync.isLoading,
          channel: channel,
          chat: chat,
          sameChannel: sameChannel,
          roomState: roomState,
          connected: connected,
          room: room,
          titleText: titleText,
        ),
      ),
    );
  }

  Widget _body({
    required ThemeData theme,
    required bool channelsLoading,
    required VoiceChannel? channel,
    required Chat? chat,
    required bool sameChannel,
    required VoiceRoomState roomState,
    required bool connected,
    required Room? room,
    required String titleText,
  }) {
    final warning = sameChannel ? roomState.warning : null;

    Widget content;
    if (connected && room != null) {
      content = _connectedBody(room, titleText);
    } else if (sameChannel && roomState.ended) {
      content = _message(
        icon: Icons.call_end_rounded,
        text: 'Голосовой канал завершён',
        actionLabel: 'Назад',
        onAction: _popSafely,
      );
    } else if (sameChannel && roomState.error != null) {
      content = _message(
        icon: Icons.wifi_off_rounded,
        text: roomState.error!,
        actionLabel: 'Повторить',
        onAction: () {
          if (channel != null) {
            unawaited(ref.read(voiceRoomProvider.notifier).join(channel));
          }
        },
        secondaryLabel: 'Назад',
        onSecondary: _popSafely,
      );
    } else if (channel == null) {
      if (channelsLoading) {
        content = const Center(child: CircularProgressIndicator());
      } else {
        content = _message(
          icon: Icons.volume_off_rounded,
          text: 'Канал не найден',
          actionLabel: 'Назад',
          onAction: _popSafely,
        );
      }
    } else {
      // Подключение (в т.ч. переключение с другого канала).
      content = Center(
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            const CircularProgressIndicator(),
            const SizedBox(height: 16),
            Text(
              'Подключение к «${channel.name}»…',
              style: const TextStyle(color: Colors.white70),
            ),
          ],
        ),
      );
    }

    return Column(
      children: [
        if (warning != null)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            color: const Color(0x33FFB74D),
            child: Row(
              children: [
                const Icon(
                  Icons.warning_amber_rounded,
                  color: Color(0xFFFFB74D),
                  size: 16,
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    warning,
                    style: const TextStyle(
                      color: Color(0xFFFFB74D),
                      fontSize: 12,
                    ),
                  ),
                ),
              ],
            ),
          ),
        Expanded(child: content),
      ],
    );
  }

  Widget _message({
    required IconData icon,
    required String text,
    required String actionLabel,
    required VoidCallback onAction,
    String? secondaryLabel,
    VoidCallback? onSecondary,
  }) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(icon, size: 56, color: Colors.white38),
            const SizedBox(height: 16),
            Text(
              text,
              textAlign: TextAlign.center,
              style: const TextStyle(color: Colors.white, fontSize: 16),
            ),
            const SizedBox(height: 20),
            FilledButton.tonal(onPressed: onAction, child: Text(actionLabel)),
            if (secondaryLabel != null && onSecondary != null) ...[
              const SizedBox(height: 8),
              TextButton(
                onPressed: onSecondary,
                style: TextButton.styleFrom(foregroundColor: Colors.white70),
                child: Text(secondaryLabel),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _connectedBody(Room room, String titleText) {
    final participants = roomParticipants(room);
    final screen = roomScreenShareTrack(room);
    return Column(
      children: [
        if (screen != null) _screenShareView(screen),
        Expanded(child: _participantGrid(participants)),
        _controls(room),
      ],
    );
  }

  Widget _screenShareView(
    ({VideoTrack track, Participant owner}) screen,
  ) {
    final profile = voiceParticipantProfile(screen.owner);
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
      child: GestureDetector(
        onTap: () => _openScreenFullscreen(
          screen.track,
          'Экран: ${profile.name}',
        ),
        child: Container(
          height: 200,
          width: double.infinity,
          decoration: BoxDecoration(
            color: Colors.black,
            borderRadius: BorderRadius.circular(16),
            border: Border.all(color: Colors.white24),
          ),
          clipBehavior: Clip.antiAlias,
          child: Stack(
            fit: StackFit.expand,
            children: [
              VideoTrackRenderer(screen.track, fit: VideoViewFit.contain),
              Positioned(
                left: 8,
                right: 8,
                bottom: 8,
                child: Row(
                  children: [
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: Colors.black54,
                        borderRadius: BorderRadius.circular(8),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(
                            Icons.screen_share_rounded,
                            size: 14,
                            color: _green,
                          ),
                          const SizedBox(width: 4),
                          Text(
                            'Экран: ${profile.name}',
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 12,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const Spacer(),
                    const Icon(
                      Icons.fullscreen_rounded,
                      color: Colors.white70,
                      size: 20,
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _participantGrid(List<Participant> participants) {
    final theme = Theme.of(context);
    if (participants.isEmpty) {
      return const Center(
        child: Text(
          'В канале пока никого',
          style: TextStyle(color: Colors.white54),
        ),
      );
    }
    if (participants.length == 1) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 380),
            child: AspectRatio(
              aspectRatio: 3 / 4,
              child: _participantTile(participants.first, theme),
            ),
          ),
        ),
      );
    }
    return LayoutBuilder(
      builder: (context, constraints) {
        final n = participants.length;
        int cols;
        double ratio;
        if (constraints.maxWidth >= 900) {
          cols = n <= 4 ? 2 : 3;
          ratio = 4 / 3;
        } else if (constraints.maxWidth >= 560) {
          cols = n <= 2 ? 2 : 3;
          ratio = 1;
        } else {
          cols = 2;
          ratio = 3 / 4;
        }
        if (n < cols) cols = n;
        return GridView.builder(
          padding: const EdgeInsets.all(8),
          itemCount: n,
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: cols,
            mainAxisSpacing: 8,
            crossAxisSpacing: 8,
            childAspectRatio: ratio,
          ),
          itemBuilder: (_, i) => _participantTile(participants[i], theme),
        );
      },
    );
  }

  Widget _participantTile(Participant p, ThemeData theme) {
    final isLocal = p is LocalParticipant;
    final profile = voiceParticipantProfile(p);
    final video = participantCameraTrack(p);
    final speaking = p.isSpeaking;
    final muted = p.isMuted;
    return AnimatedContainer(
      duration: const Duration(milliseconds: 140),
      decoration: BoxDecoration(
        color: _card,
        borderRadius: BorderRadius.circular(18),
        border: Border.all(
          color: speaking ? _green : Colors.white12,
          width: speaking ? 3 : 1,
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: Stack(
        fit: StackFit.expand,
        children: [
          if (video != null)
            VideoTrackRenderer(
              video,
              fit: VideoViewFit.cover,
              mirrorMode: isLocal
                  ? VideoViewMirrorMode.mirror
                  : VideoViewMirrorMode.off,
            )
          else
            Container(
              color: _card,
              child: Center(
                child: Avatar(
                  name: profile.name,
                  radius: 32,
                  imageUrl: profile.avatarUrl,
                ),
              ),
            ),
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: Container(
              padding: const EdgeInsets.fromLTRB(8, 18, 8, 8),
              decoration: const BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.transparent, Colors.black54],
                ),
              ),
              child: Row(
                children: [
                  Icon(
                    muted ? Icons.mic_off_rounded : Icons.mic_rounded,
                    size: 15,
                    color: muted ? const Color(0xFFFF8A80) : Colors.white70,
                  ),
                  const SizedBox(width: 5),
                  Expanded(
                    child: Text(
                      isLocal ? '${profile.name} (вы)' : profile.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _controls(Room room) {
    final notifier = ref.read(voiceRoomProvider.notifier);
    final local = room.localParticipant;
    final micOn = local?.isMicrophoneEnabled() ?? false;
    final camOn = local?.isCameraEnabled() ?? false;
    final sharing = local?.isScreenShareEnabled() ?? false;
    final canShare = !kIsWeb &&
        (Platform.isAndroid ||
            Platform.isLinux ||
            Platform.isWindows ||
            Platform.isMacOS);
    return Container(
      decoration: const BoxDecoration(
        color: Color(0x66000000),
        border: Border(top: BorderSide(color: Colors.white12)),
      ),
      padding: const EdgeInsets.fromLTRB(8, 10, 8, 10),
      child: SafeArea(
        top: false,
        child: Row(
          mainAxisAlignment: MainAxisAlignment.center,
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 14,
          children: [
            _controlButton(
              icon: micOn ? Icons.mic_rounded : Icons.mic_off_rounded,
              label: micOn ? 'Микрофон' : 'Микрофон выкл.',
              danger: !micOn,
              onTap: () async {
                await notifier.toggleMic();
                if (mounted) setState(() {});
              },
            ),
            _controlButton(
              icon: camOn ? Icons.videocam_rounded : Icons.videocam_off_rounded,
              label: camOn ? 'Камера' : 'Камера выкл.',
              danger: !camOn,
              onTap: () async {
                await notifier.toggleCamera();
                if (mounted) setState(() {});
              },
            ),
            _controlButton(
              icon: sharing
                  ? Icons.stop_screen_share_rounded
                  : Icons.screen_share_rounded,
              label: sharing ? 'Остановить' : 'Экран',
              highlight: sharing,
              active: canShare,
              onTap: _toggleScreenShare,
            ),
            _controlButton(
              icon: Icons.call_end_rounded,
              label: 'Выйти',
              background: _endRed,
              onTap: _leave,
            ),
          ],
        ),
      ),
    );
  }

  Widget _controlButton({
    required IconData icon,
    required String label,
    required VoidCallback onTap,
    bool active = true,
    bool danger = false,
    bool highlight = false,
    Color? background,
  }) {
    final Color bg;
    final Color fg;
    if (background != null) {
      bg = background;
      fg = Colors.white;
    } else if (highlight) {
      bg = const Color(0xFF2E7D32);
      fg = Colors.white;
    } else if (!active) {
      bg = Colors.white10;
      fg = Colors.white38;
    } else if (danger) {
      bg = const Color(0x33FF8A80);
      fg = const Color(0xFFFF8A80);
    } else {
      bg = Colors.white.withValues(alpha: 0.12);
      fg = Colors.white;
    }
    return Semantics(
      button: true,
      label: label,
      child: Tooltip(
        message: label,
        child: InkWell(
          onTap: active ? onTap : null,
          borderRadius: BorderRadius.circular(16),
          child: SizedBox(
            width: 68,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Container(
                  width: 52,
                  height: 52,
                  decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
                  child: Icon(icon, color: fg, size: 25),
                ),
                const SizedBox(height: 4),
                Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(color: Colors.white70, fontSize: 10),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  int _countParticipants(Room? room) {
    if (room == null) return 0;
    return room.remoteParticipants.length + (room.localParticipant != null ? 1 : 0);
  }

  String _elapsed(DateTime? startedAt) {
    if (startedAt == null) return '';
    final d = DateTime.now().difference(startedAt);
    final m = d.inMinutes.remainder(60).toString().padLeft(2, '0');
    final s = d.inSeconds.remainder(60).toString().padLeft(2, '0');
    return '${d.inHours > 0 ? '${d.inHours}:' : ''}$m:$s';
  }
}
