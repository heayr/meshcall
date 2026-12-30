import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:livekit_client/livekit_client.dart';
import 'package:material_ui/material_ui.dart';

import '../calls_provider.dart';
import '../chats_provider.dart';
import '../media_settings.dart';
import '../models.dart';
import '../pb.dart';
import '../widgets/avatar.dart';

/// Экран звонка (мокап «Звонок dark»): видео собеседника на весь экран,
/// своё видео — перетаскиваемый PiP, переключатели в нижней строке,
/// красная кнопка «Завершить» по центру под ними.
///
/// Выход с экрана (назад/поп) НЕ завершает вызов: он продолжается в фоне
/// (foreground service на Android), а в shell появляется мини-баннер для
/// возврата к звонку или завершения — см. CallMiniBanner.
class CallScreen extends ConsumerStatefulWidget {
  const CallScreen({super.key, required this.chatId});

  final String chatId;

  @override
  ConsumerState<CallScreen> createState() => _CallScreenState();
}

class _CallScreenState extends ConsumerState<CallScreen> {
  static const _bg = Color(0xFF12161C);
  static const _endRed = Color(0xFFE53935);
  static const _pipSize = Size(104, 140);

  Timer? _ticker;
  Timer? _dismiss;

  /// Позиция своего видео (PiP); null — позиция по умолчанию (справа сверху).
  Offset? _pipOffset;

  /// Вызов уже существовал (для корректного статуса до создания записи / после завершения).
  bool _hadCall = false;

  /// Комната текущего соединения: слушаем события (mute/unmute/publish),
  /// чтобы интерфейс обновлялся сразу, а не по тикеру.
  Room? _watchedRoom;

  void _onRoomNotify() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _ticker?.cancel();
    _dismiss?.cancel();
    _watchedRoom?.removeListener(_onRoomNotify);
    _watchedRoom = null;
    // Выход с экрана НЕ завершает вызов: звонок продолжается в фоне,
    // в shell показывается CallMiniBanner (возврат/завершение).
    super.dispose();
  }

  /// Закрыть экран с задержкой (показать статус/ошибку).
  void _scheduleDismiss(Duration delay) {
    _dismiss?.cancel();
    _dismiss = Timer(delay, () {
      if (mounted) context.pop();
    });
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final state = ref.watch(callsProvider);
    final call = state.callFor(widget.chatId);
    if (call != null) _hadCall = true;
    final session = state.session;
    final connected = session != null && session.call.chatId == widget.chatId;
    // Входящий звонок (ringing) — показываем «Ответить»/«Отклонить».
    final incomingCall =
        session == null &&
            state.pending == null &&
            state.outgoing == null &&
            state.incoming?.chatId == widget.chatId
        ? state.incoming
        : null;

    // Вызов завершился удалённо — закрыть экран с паузой.
    ref.listen(callsProvider, (prev, next) {
      if (prev?.callFor(widget.chatId) != null &&
          next.callFor(widget.chatId) == null) {
        _scheduleDismiss(const Duration(milliseconds: 1200));
      }
    });
    // Ошибка (отклонён/не удалось подключиться) — закрыть через паузу.
    if (state.error != null && session == null && _dismiss == null) {
      _scheduleDismiss(const Duration(seconds: 2));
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

    // Слушаем события комнаты (mute/unmute/publish/unsubscribe) — интерфейс
    // обновляется сразу, без ожидания тикера.
    if (connected && _watchedRoom != session.room) {
      _watchedRoom?.removeListener(_onRoomNotify);
      _watchedRoom = session.room;
      session.room.addListener(_onRoomNotify);
    } else if (!connected && _watchedRoom != null) {
      _watchedRoom!.removeListener(_onRoomNotify);
      _watchedRoom = null;
    }

    final remoteTrack = connected ? _remoteVideoTrack(session) : null;
    final localTrack = connected ? _localVideoTrack(session) : null;
    // Собеседник в соединении, но камера выключена — заглушка вместо кадра.
    final remoteCamOff = connected && remoteTrack == null;

    final statusText = _statusText(theme, state, call, connected);
    final title = _chatTitle(state, call);

    return Scaffold(
      backgroundColor: _bg,
      body: Stack(
        fit: StackFit.expand,
        children: [
          // Фон: видео собеседника либо заглушка с аватаром.
          if (remoteTrack != null)
            Positioned.fill(
              child: VideoTrackRenderer(
                remoteTrack,
                fit: VideoViewFit.cover,
                mirrorMode: VideoViewMirrorMode.off,
              ),
            )
          else
            Positioned.fill(
              child: Center(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Avatar(
                      name: title,
                      radius: 52,
                      imageUrl: _peerAvatar(state, call),
                    ),
                    const SizedBox(height: 20),
                    Text(
                      title,
                      style: theme.textTheme.headlineSmall?.copyWith(
                        color: Colors.white,
                      ),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      remoteCamOff ? 'Камера выключена' : statusText,
                      style: theme.textTheme.bodyLarge?.copyWith(
                        color: Colors.white70,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          // Своё видео: перетаскиваемый PiP (или заглушка при выключенной камере).
          if (connected) _pip(localTrack),
          // Верх: имя и длительность (поверх видео).
          if (remoteTrack != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              child: SafeArea(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(16, 20, 16, 0),
                  child: Column(
                    children: [
                      Text(
                        title,
                        style: theme.textTheme.titleLarge?.copyWith(
                          color: Colors.white,
                          shadows: const [
                            Shadow(color: Colors.black54, blurRadius: 8),
                          ],
                        ),
                      ),
                      const SizedBox(height: 4),
                      Text(
                        statusText,
                        style: theme.textTheme.bodyMedium?.copyWith(
                          color: Colors.white70,
                          shadows: const [
                            Shadow(color: Colors.black54, blurRadius: 8),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          // Низ: для входящего — «Отклонить»/«Ответить», иначе
          // переключатели + кнопка «Завершить».
          Positioned(
            bottom: 0,
            left: 0,
            right: 0,
            child: SafeArea(
              child: incomingCall != null
                  ? _incomingControls(incomingCall)
                  : _controls(state, connected, theme),
            ),
          ),
        ],
      ),
    );
  }

  /// Имя собеседника: из чата (expand.members) либо «Входящий вызов».
  String _chatTitle(CallState state, CallInfo? call) {
    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    final chatId = call?.chatId ?? widget.chatId;
    for (final chat in chats) {
      if (chat.id == chatId) return chat.title;
    }
    return 'Собеседник';
  }

  /// Аватар собеседника (URL или null — инициалы).
  String? _peerAvatar(CallState state, CallInfo? call) {
    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    final chatId = call?.chatId ?? widget.chatId;
    for (final chat in chats) {
      if (chat.id == chatId) {
        return avatarUrlFor(chat.otherId, chat.avatarFile);
      }
    }
    return null;
  }

  String _statusText(
    ThemeData theme,
    CallState state,
    CallInfo? call,
    bool connected,
  ) {
    if (connected) {
      final started = state.session!.startedAt;
      final d = DateTime.now().difference(started);
      final m = d.inMinutes.remainder(60).toString().padLeft(2, '0');
      final s = d.inSeconds.remainder(60).toString().padLeft(2, '0');
      return '${d.inHours > 0 ? '${d.inHours}:' : ''}$m:$s';
    }
    if (state.error != null) return state.error!;
    if (call == null) return _hadCall ? 'Вызов завершён' : 'Вызов…';
    if (call.status == 'ringing' && state.incoming?.id == call.id) {
      return 'Входящий вызов';
    }
    if (state.connecting || call.status == 'accepted') return 'Подключение…';
    return 'Вызов…';
  }

  /// Камера собеседника. Пропускаем publication с `muted == true`: при
  /// выключенной камере нативный рендерер не скрывается и показывает
  /// замерший последний кадр — вместо него рисуем заглушку (аватар).
  VideoTrack? _remoteVideoTrack(CallSession session) {
    for (final participant in session.room.remoteParticipants.values) {
      final publication = participant.getTrackPublicationBySource(
        TrackSource.camera,
      );
      if (publication == null || publication.muted) continue;
      // `is` по миксину VideoTrack не промоутит — явное приведение.
      final track = publication.track;
      if (track is VideoTrack) return track as VideoTrack;
    }
    return null;
  }

  /// Своё видео. При выключенной камере возвращаем null — PiP покажет
  /// заглушку вместо замершего кадра.
  VideoTrack? _localVideoTrack(CallSession session) {
    final local = session.room.localParticipant;
    if (local == null) return null;
    final publication = local.getTrackPublicationBySource(TrackSource.camera);
    if (publication == null || publication.muted) return null;
    final track = publication.track;
    return track is VideoTrack ? track as VideoTrack : null;
  }

  /// Перетаскиваемое своё видео (PiP), по умолчанию — справа сверху.
  /// При выключенной камере ([track] == null) — заглушка с иконкой,
  /// а не замерший последний кадр.
  Widget _pip(VideoTrack? track) {
    final screen = MediaQuery.of(context).size;
    final defaultPos = Offset(screen.width - _pipSize.width - 16, 96);
    final pos = _pipOffset ?? defaultPos;
    final left = pos.dx.clamp(8.0, screen.width - _pipSize.width - 8);
    final top = pos.dy.clamp(8.0, screen.height - _pipSize.height - 8);

    return Positioned(
      left: left,
      top: top,
      child: GestureDetector(
        onPanUpdate: (details) {
          setState(() {
            _pipOffset = Offset(
              (pos.dx + details.delta.dx).clamp(
                8.0,
                screen.width - _pipSize.width - 8,
              ),
              (pos.dy + details.delta.dy).clamp(
                8.0,
                screen.height - _pipSize.height - 8,
              ),
            );
          });
        },
        child: Container(
          width: _pipSize.width,
          height: _pipSize.height,
          decoration: BoxDecoration(
            color: Colors.black,
            borderRadius: BorderRadius.circular(16),
            border: Border.all(color: Colors.white24),
          ),
          clipBehavior: Clip.antiAlias,
          child: track == null
              ? Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    const Icon(Icons.videocam_off_rounded, color: Colors.white54, size: 28),
                    const SizedBox(height: 6),
                    Text(
                      'Камера выкл.',
                      style: TextStyle(color: Colors.white54, fontSize: 11),
                    ),
                  ],
                )
              : VideoTrackRenderer(
                  track,
                  fit: VideoViewFit.cover,
                  // Своя камера — зеркально (селфи-режим).
                  mirrorMode: VideoViewMirrorMode.mirror,
                ),
        ),
      ),
    );
  }

  /// Входящий звонок: «Отклонить», «Ответить» и «Ответить с камерой».
  /// Последний перекрывает настройку startWithCameraOff — камера включается
  /// сразу при ответе.
  Widget _incomingControls(CallInfo call) {
    final notifier = ref.read(callsProvider.notifier);
    return Padding(
      padding: const EdgeInsets.only(bottom: 16),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.center,
        spacing: 28,
        children: [
          _incomingButton(
            icon: Icons.call_end_rounded,
            color: _endRed,
            label: 'Отклонить',
            onTap: () {
              notifier.decline(call);
              if (mounted) context.pop();
            },
          ),
          _incomingButton(
            icon: Icons.videocam_rounded,
            color: const Color(0xFF1565C0),
            label: 'С камерой',
            onTap: () => notifier.accept(call, withCamera: true),
          ),
          _incomingButton(
            icon: Icons.call_rounded,
            color: const Color(0xFF2E7D32),
            label: 'Ответить',
            onTap: () => notifier.accept(call),
          ),
        ],
      ),
    );
  }

  Widget _incomingButton({
    required IconData icon,
    required Color color,
    required String label,
    required VoidCallback onTap,
  }) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Semantics(
          button: true,
          label: label,
          child: InkWell(
            onTap: onTap,
            customBorder: const CircleBorder(),
            child: Container(
              width: 64,
              height: 64,
              decoration: BoxDecoration(color: color, shape: BoxShape.circle),
              child: Icon(icon, color: Colors.white, size: 30),
            ),
          ),
        ),
        const SizedBox(height: 8),
        Text(label, style: const TextStyle(color: Colors.white, fontSize: 13)),
      ],
    );
  }

  /// Нижняя строка: предупреждение (если есть) + микрофон / камера / динамик
  /// + «Завершить» по центру.
  Widget _controls(CallState state, bool connected, ThemeData theme) {
    final local = connected ? state.session!.room.localParticipant : null;
    final micOn = local?.isMicrophoneEnabled() ?? false;
    final camOn = local?.isCameraEnabled() ?? false;

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (state.warning != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              spacing: 6,
              children: [
                const Icon(Icons.warning_amber_rounded, color: Color(0xFFFFB74D), size: 16),
                Flexible(
                  child: Text(
                    state.warning!,
                    style: const TextStyle(color: Color(0xFFFFB74D), fontSize: 13),
                    textAlign: .center,
                  ),
                ),
              ],
            ),
          ),
        Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            _toggleButton(
              icon: micOn ? Icons.mic_rounded : Icons.mic_off_rounded,
              active: connected,
              danger: !micOn,
              tooltip: micOn ? 'Выключить микрофон' : 'Включить микрофон',
              onTap: () => _toggleSource(TrackSource.microphone),
            ),
            const SizedBox(width: 28),
            _toggleButton(
              icon: camOn ? Icons.videocam_rounded : Icons.videocam_off_rounded,
              active: connected,
              danger: !camOn,
              tooltip: camOn ? 'Выключить камеру' : 'Включить камеру',
              onTap: () => _toggleSource(TrackSource.camera),
            ),
            if (connected && camOn && _isMobile) ...[
              const SizedBox(width: 28),
              _toggleButton(
                icon: Icons.cameraswitch_rounded,
                active: connected,
                danger: false,
                tooltip: 'Сменить камеру',
                onTap: _switchCamera,
              ),
            ],
            const SizedBox(width: 28),
            _toggleButton(
              icon: _speakerOn
                  ? Icons.surround_sound_rounded
                  : Icons.hearing_rounded,
              active: connected,
              danger: false,
              tooltip: _speakerOn ? 'Динамик' : 'Earpiece',
              onTap: _toggleSpeaker,
            ),
          ],
        ),
        const SizedBox(height: 20),
        SizedBox(
          width: 220,
          height: 52,
          child: FilledButton.icon(
            onPressed: () {
              ref.read(callsProvider.notifier).endCall();
              context.pop();
            },
            icon: const Icon(Icons.call_end_rounded),
            label: const Text('Завершить'),
            style: FilledButton.styleFrom(
              backgroundColor: _endRed,
              foregroundColor: Colors.white,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(26),
              ),
              textStyle: const TextStyle(
                fontSize: 16,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ),
        const SizedBox(height: 16),
      ],
    );
  }

  bool _speakerOn = true;

  /// Мобильные платформы: переключение фронт/тыловая камера имеет смысл.
  /// На web (iPhone PWA) тоже мобильный UI — камера переключается.
  bool get _isMobile => kIsWeb || Platform.isAndroid || Platform.isIOS;

  /// Переключить камеру фронт↔тыл (только мобильные). Читает текущую позицию
  /// из опубликованного трека и просит livekit пересоздать трек с новой позицией.
  Future<void> _switchCamera() async {
    final local = ref.read(callsProvider).session?.room.localParticipant;
    if (local == null) return;
    final publication = local.getTrackPublicationBySource(TrackSource.camera);
    final track = publication?.track;
    if (track is! LocalVideoTrack) return;
    try {
      final options = track.currentOptions;
      if (options is! CameraCaptureOptions) return;
      await track.setCameraPosition(options.cameraPosition.switched());
      if (mounted) setState(() {});
    } catch (_) {
      // Переключение не удалось — камера остаётся на прежней позиции.
    }
  }

  /// Круглая кнопка-переключатель (тап-зона 56 dp).
  Widget _toggleButton({
    required IconData icon,
    required bool active,
    required bool danger,
    required String tooltip,
    required VoidCallback onTap,
  }) {
    final iconColor = !active
        ? Colors.white38
        : danger
        ? const Color(0xFFFF8A80)
        : Colors.white;
    return Semantics(
      button: true,
      label: tooltip,
      child: Tooltip(
        message: tooltip,
        child: InkWell(
          onTap: active ? onTap : null,
          customBorder: const CircleBorder(),
          child: Container(
            width: 56,
            height: 56,
            decoration: BoxDecoration(
              color: Colors.white.withValues(alpha: active ? 0.12 : 0.06),
              shape: BoxShape.circle,
            ),
            child: Icon(icon, color: iconColor, size: 26),
          ),
        ),
      ),
    );
  }

  Future<void> _toggleSource(TrackSource source) async {
    final session = ref.read(callsProvider).session;
    final local = session?.room.localParticipant;
    if (local == null) return;
    final enabled = source == TrackSource.microphone
        ? !local.isMicrophoneEnabled()
        : !local.isCameraEnabled();
    try {
      if (source == TrackSource.microphone) {
        final publication = await local.setMicrophoneEnabled(enabled);
        if (enabled) {
          // Трек пересоздан с дефолтами — эхоподавление нужно вернуть.
          await applyEchoCancellation(publication?.track);
          if (!local.isMicrophoneEnabled()) {
            ref.read(callsProvider.notifier).showMediaWarning(
              'Микрофон не работает — проверьте настройки звука',
            );
          }
        }
      } else {
        // Явные параметры качества/устройства — не полагаемся на дефолты.
        await local.setCameraEnabled(
          enabled,
          cameraCaptureOptions: cameraOptionsFor(ref.read(mediaSettingsProvider)),
        );
      }
    } catch (_) {
      // Публикация не удалась — состояние не меняется.
      if (enabled) {
        ref.read(callsProvider.notifier).showMediaWarning(
          source == TrackSource.microphone
              ? 'Микрофон не работает — проверьте настройки звука'
              : 'Камера не работает — проверьте настройки камеры',
        );
      }
    }
    if (mounted) setState(() {});
  }

  Future<void> _toggleSpeaker() async {
    _speakerOn = !_speakerOn;
    if (mounted) setState(() {});
    try {
      await AudioManager.instance.setSpeakerOutputPreferred(_speakerOn);
    } catch (_) {
      // Маршрутизация звука не критична.
    }
  }
}
