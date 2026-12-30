import 'dart:async';

import 'package:audioplayers/audioplayers.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../calls_provider.dart';
import '../chats_provider.dart';
import '../models.dart';
import '../pb.dart';
import '../router.dart';
import '../sound_settings.dart';
import 'avatar.dart';

/// Глобальный слой поверх всего приложения (включая экраны чата и звонка):
/// карточка входящего вызова + рингтон, пока вызов в статусе ringing.
///
/// Вставляется в `MaterialApp.router(builder:)`, поэтому виден и внутри
/// pushed-маршрутов `/chat/:id` и `/call/:chatId`.
class IncomingCallLayer extends ConsumerStatefulWidget {
  const IncomingCallLayer({super.key, required this.child});

  final Widget child;

  @override
  ConsumerState<IncomingCallLayer> createState() => _IncomingCallLayerState();
}

class _IncomingCallLayerState extends ConsumerState<IncomingCallLayer> {
  final AudioPlayer _ringPlayer = AudioPlayer();

  /// Id вызова, для которого сейчас играет рингтон (null — не звонит).
  String? _ringingCallId;

  /// Id звука, который сейчас играет (для смены выбора без перезапуска звонка).
  String? _ringingSoundId;
  bool _ringStarted = false;

  static const _endRed = Color(0xFFE53935);

  @override
  void dispose() {
    unawaited(_stopRingtone());
    unawaited(_ringPlayer.dispose());
    super.dispose();
  }

  /// Включает/выключает рингтон при смене входящего вызова или звука.
  void _syncRingtone(String? callId, String soundId) {
    if (callId == null) {
      if (_ringStarted || _ringingCallId != null) {
        _ringingCallId = null;
        _ringingSoundId = null;
        unawaited(_stopRingtone());
      }
      return;
    }
    if (callId == _ringingCallId && soundId == _ringingSoundId) return;
    // Тот же вызов, но пользователь сменил звук — перезапускаем с новым.
    final restart = _ringStarted;
    _ringingCallId = callId;
    _ringingSoundId = soundId;
    unawaited(_startRingtone(soundId, restart: restart));
  }

  Future<void> _startRingtone(String soundId, {bool restart = false}) async {
    if (_ringStarted && !restart) return;
    _ringStarted = true;
    try {
      await _ringPlayer.setReleaseMode(ReleaseMode.loop);
      await _ringPlayer.stop();
      await _ringPlayer.play(AssetSource(ringtoneAsset(soundId)));
    } catch (e) {
      debugPrint('ringtone: не удалось запустить: $e');
    }
  }

  Future<void> _stopRingtone() async {
    if (!_ringStarted) return;
    _ringStarted = false;
    try {
      await _ringPlayer.stop();
    } catch (_) {
      // Плеер уже освобождён.
    }
  }

  @override
  Widget build(BuildContext context) {
    final incoming = ref.watch(callsProvider.select((s) => s.incoming));
    final soundId = ref.watch(soundSettingsProvider).ringtone;
    _syncRingtone(incoming?.id, soundId);
    if (incoming == null) return widget.child;
    return Stack(
      children: [
        widget.child,
        Positioned.fill(child: _incomingCard(context, incoming)),
      ],
    );
  }

  /// Карточка входящего вызова: аватар, имя, «Отклонить» / «Ответить».
  Widget _incomingCard(BuildContext context, CallInfo call) {
    final theme = Theme.of(context);
    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    var title = 'Входящий вызов';
    String? peerAvatar;
    for (final chat in chats) {
      if (chat.id == call.chatId) {
        title = chat.title;
        peerAvatar = avatarUrlFor(chat.otherId, chat.avatarFile);
        break;
      }
    }
    final notifier = ref.read(callsProvider.notifier);

    return SafeArea(
      child: Align(
        alignment: Alignment.bottomCenter,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Material(
            color: theme.colorScheme.surfaceContainerHighest,
            borderRadius: BorderRadius.circular(20),
            elevation: 6,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Row(
                    children: [
                      Avatar(name: title, radius: 22, imageUrl: peerAvatar),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: .start,
                          children: [
                            Text(
                              title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleMedium,
                            ),
                            Text(
                              'Входящий вызов',
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: theme.colorScheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 14),
                  Row(
                    children: [
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: () => notifier.decline(call),
                          icon: const Icon(Icons.call_end_rounded),
                          label: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: const Text('Отклонить', maxLines: 1),
                          ),
                          style: FilledButton.styleFrom(
                            backgroundColor: _endRed,
                            foregroundColor: Colors.white,
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: () {
                            ref
                                .read(routerProvider)
                                .push('/call/${call.chatId}');
                            notifier.accept(call, withCamera: true);
                          },
                          icon: const Icon(Icons.videocam_rounded),
                          label: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: const Text('С камерой', maxLines: 1),
                          ),
                          style: FilledButton.styleFrom(
                            backgroundColor: const Color(0xFF1565C0),
                            foregroundColor: Colors.white,
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: () {
                            ref
                                .read(routerProvider)
                                .push('/call/${call.chatId}');
                            notifier.accept(call);
                          },
                          icon: const Icon(Icons.call_rounded),
                          label: const Text('Ответить'),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
