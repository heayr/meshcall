import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../calls_provider.dart';
import '../chats_provider.dart';
import '../models.dart';

/// Мини-баннер активного звонка в оболочке (shell): виден, когда экран звонка
/// свёрнут (звонок продолжается в фоне). Тап — вернуться к звонку,
/// красная кнопка — завершить. Входящий звонок не показываем — его обслуживает
/// глобальный IncomingCallLayer.
class CallMiniBanner extends ConsumerWidget {
  const CallMiniBanner({super.key});

  static const _green = Color(0xFF30D158);
  static const _endRed = Color(0xFFE53935);

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final state = ref.watch(callsProvider);
    // Только активный звонок: установленное соединение либо исходящий/подключение.
    final active =
        state.session != null ||
        state.outgoing != null ||
        (state.pending != null && state.error == null);
    if (!active) return const SizedBox.shrink();
    final theme = Theme.of(context);

    final chatId =
        state.session?.call.chatId ??
        state.outgoing?.chatId ??
        state.pending!.chatId;
    final connected = state.session != null;
    final title = _chatTitle(ref, chatId);
    final subtitle = connected ? _duration(state.session!) : 'Вызов…';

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
          onTap: () => context.push('/call/$chatId'),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 6, 4, 6),
            child: Row(
              children: [
                Container(
                  width: 36,
                  height: 36,
                  decoration: BoxDecoration(
                    color: _green.withValues(alpha: 0.15),
                    shape: BoxShape.circle,
                  ),
                  child: Icon(
                    connected ? Icons.call_rounded : Icons.call_outlined,
                    color: _green,
                    size: 20,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.titleSmall,
                      ),
                      Text(
                        subtitle,
                        style: theme.textTheme.bodySmall?.copyWith(
                          color: theme.colorScheme.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
                IconButton(
                  icon: const Icon(Icons.call_end_rounded, color: _endRed),
                  tooltip: 'Завершить звонок',
                  onPressed: () => ref.read(callsProvider.notifier).endCall(),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  String _chatTitle(WidgetRef ref, String chatId) {
    final chats = ref.watch(chatsProvider);
    for (final chat in chats.value ?? const <Chat>[]) {
      if (chat.id == chatId) return chat.title;
    }
    return 'Собеседник';
  }

  String _duration(CallSession session) {
    final d = DateTime.now().difference(session.startedAt);
    final m = d.inMinutes.remainder(60).toString().padLeft(2, '0');
    final s = d.inSeconds.remainder(60).toString().padLeft(2, '0');
    return '${d.inHours > 0 ? '${d.inHours}:' : ''}$m:$s';
  }
}