import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:livekit_client/livekit_client.dart';
import 'package:material_ui/material_ui.dart';

import '../voice_provider.dart';

/// Мини-панель активного голосового канала: видна в оболочке и в чате,
/// когда экран голосового канала свёрнут. Тап — развернуть обратно,
/// кнопки — микрофон и «Выйти» (комната живёт, пока не выйдешь явно).
class VoiceMiniPanel extends ConsumerWidget {
  const VoiceMiniPanel({super.key});

  static const _green = Color(0xFF30D158);
  static const _endRed = Color(0xFFE53935);

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final state = ref.watch(voiceRoomProvider);
    if (!state.active) return const SizedBox.shrink();
    final theme = Theme.of(context);
    final room = state.room;
    return Container(
      margin: const EdgeInsets.fromLTRB(8, 4, 8, 6),
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(16),
        border: Border.all(color: theme.colorScheme.outlineVariant),
      ),
      clipBehavior: Clip.antiAlias,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: () => context.push('/voice/${state.channelId}'),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 6, 4, 6),
            child: room == null
                ? _connectingRow(context, ref, theme, state)
                : AnimatedBuilder(
                    animation: room,
                    builder: (context, _) =>
                        _connectedRow(context, ref, theme, state, room),
                  ),
          ),
        ),
      ),
    );
  }

  Widget _leading(ThemeData theme, {required bool connecting}) {
    return Container(
      width: 36,
      height: 36,
      decoration: const BoxDecoration(
        color: Color(0x2630D158),
        shape: BoxShape.circle,
      ),
      child: connecting
          ? const Padding(
              padding: EdgeInsets.all(9),
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : const Icon(Icons.graphic_eq_rounded, color: _green, size: 20),
    );
  }

  Widget _connectingRow(
    BuildContext context,
    WidgetRef ref,
    ThemeData theme,
    VoiceRoomState state,
  ) {
    return Row(
      children: [
        _leading(theme, connecting: true),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                state.channelName.isEmpty
                    ? 'Голосовой канал'
                    : state.channelName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleSmall,
              ),
              Text(
                'Подключение…',
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
        IconButton(
          icon: const Icon(Icons.call_end_rounded, color: _endRed),
          tooltip: 'Выйти из канала',
          onPressed: () => ref.read(voiceRoomProvider.notifier).leave(),
        ),
      ],
    );
  }

  Widget _connectedRow(
    BuildContext context,
    WidgetRef ref,
    ThemeData theme,
    VoiceRoomState state,
    Room room,
  ) {
    final local = room.localParticipant;
    final micOn = local?.isMicrophoneEnabled() ?? false;
    final sharing = local?.isScreenShareEnabled() ?? false;
    final count =
        room.remoteParticipants.length + (local != null ? 1 : 0);
    final subtitle = [
      'В эфире',
      if (sharing) 'экран',
      '$count уч.',
    ].join(' · ');
    return Row(
      children: [
        _leading(theme, connecting: false),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                state.channelName.isEmpty
                    ? 'Голосовой канал'
                    : state.channelName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleSmall,
              ),
              Text(
                subtitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
        IconButton(
          icon: Icon(
            micOn ? Icons.mic_rounded : Icons.mic_off_rounded,
            color: micOn ? null : theme.colorScheme.error,
          ),
          tooltip: micOn ? 'Выключить микрофон' : 'Включить микрофон',
          onPressed: () => ref.read(voiceRoomProvider.notifier).toggleMic(),
        ),
        IconButton(
          icon: const Icon(Icons.call_end_rounded, color: _endRed),
          tooltip: 'Выйти из канала',
          onPressed: () => ref.read(voiceRoomProvider.notifier).leave(),
        ),
      ],
    );
  }
}
