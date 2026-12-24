import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../call_history_provider.dart';
import '../calls_provider.dart';
import '../chats_provider.dart';
import '../models.dart';
import '../pb.dart';
import '../responsive.dart';
import '../widgets/avatar.dart';

/// Вкладка «Звонки»: история вызовов из коллекции `calls`.
class CallsTab extends ConsumerWidget {
  const CallsTab({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final historyAsync = ref.watch(callHistoryProvider);

    return SafeArea(
      child: Column(
        crossAxisAlignment: .stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 8, 8),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    'Звонки',
                    style: theme.textTheme.headlineMedium,
                  ),
                ),
                IconButton(
                  icon: const Icon(Icons.refresh_rounded),
                  tooltip: 'Обновить историю',
                  onPressed: () => ref.invalidate(callHistoryProvider),
                ),
              ],
            ),
          ),
          Expanded(
            child: historyAsync.when(
              data: (entries) => _list(context, ref, theme, entries),
              loading: () => const Center(child: CircularProgressIndicator()),
              error: (_, _) => _error(ref, theme),
            ),
          ),
        ],
      ),
    );
  }

  Widget _list(
    BuildContext context,
    WidgetRef ref,
    ThemeData theme,
    List<CallHistoryEntry> entries,
  ) {
    if (entries.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisAlignment: .center,
            spacing: 12,
            children: [
              Icon(
                Icons.call_outlined,
                size: 64,
                color: theme.colorScheme.onSurfaceVariant,
              ),
              Text(
                'История звонков пуста',
                style: theme.textTheme.titleMedium?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
              Text(
                'Совершите или примите звонок — он появится здесь',
                textAlign: .center,
                style: theme.textTheme.bodyMedium?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
      );
    }

    return ListView.separated(
      itemCount: entries.length,
      separatorBuilder: (_, _) => const Divider(height: 1, indent: 80),
      itemBuilder: (_, i) => _tile(context, ref, theme, entries[i]),
    );
  }

  Widget _tile(
    BuildContext context,
    WidgetRef ref,
    ThemeData theme,
    CallHistoryEntry entry,
  ) {
    final failed = entry.isMissed || entry.status == 'declined';
    final color = failed ? theme.colorScheme.error : null;
    final duration = entry.duration;
    final subtitle = duration == null
        ? entry.label
        : '${entry.label} · ${formatVoiceDuration(duration.inSeconds)}';
    IconData directionIcon;
    if (entry.status == 'declined' || entry.isMissed) {
      directionIcon = Icons.call_missed_rounded;
    } else if (entry.isOutgoing) {
      directionIcon = Icons.call_made_rounded;
    } else {
      directionIcon = Icons.call_received_rounded;
    }

    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
      onTap: () => _openChatOrCall(context, ref, entry),
      leading: Avatar(
        name: entry.peerName,
        radius: 24,
        imageUrl: avatarUrlFor(entry.peerId, entry.peerAvatar),
      ),
      title: Text(
        entry.peerName,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: theme.textTheme.titleMedium?.copyWith(
          fontWeight: FontWeight.w600,
          color: color,
        ),
      ),
      subtitle: Row(
        children: [
          Icon(directionIcon, size: 16, color: color ?? theme.colorScheme.onSurfaceVariant),
          const SizedBox(width: 6),
          Expanded(
            child: Text(
              subtitle,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.bodySmall?.copyWith(
                color: color ?? theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
        ],
      ),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            formatChatTime(entry.createdAt),
            style: theme.textTheme.bodySmall?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          const SizedBox(width: 4),
          IconButton(
            icon: const Icon(Icons.call_rounded),
            tooltip: 'Позвонить',
            color: theme.colorScheme.primary,
            onPressed: () => _callBack(context, ref, entry),
          ),
        ],
      ),
    );
  }

  /// Тап по записи: открыть чат, если он ещё есть; иначе перезвонить.
  void _openChatOrCall(
    BuildContext context,
    WidgetRef ref,
    CallHistoryEntry entry,
  ) {
    final chats = ref.read(chatsProvider).value ?? const <Chat>[];
    final chatExists = chats.any((c) => c.id == entry.chatId);
    if (chatExists) {
      openChatRoute(context, entry.chatId);
    } else {
      _callBack(context, ref, entry);
    }
  }

  Future<void> _callBack(
    BuildContext context,
    WidgetRef ref,
    CallHistoryEntry entry,
  ) async {
    final messenger = ScaffoldMessenger.of(context);
    final router = GoRouter.of(context);
    try {
      await ref
          .read(callsProvider.notifier)
          .startCall(entry.chatId, entry.peerId);
      router.push('/call/${entry.chatId}');
    } catch (_) {
      messenger.showSnackBar(
        const SnackBar(content: Text('Не удалось позвонить')),
      );
    }
  }

  Widget _error(WidgetRef ref, ThemeData theme) {
    return Center(
      child: Column(
        mainAxisAlignment: .center,
        spacing: 12,
        children: [
          Icon(
            Icons.cloud_off_rounded,
            size: 64,
            color: theme.colorScheme.onSurfaceVariant,
          ),
          Text(
            'Не удалось загрузить историю звонков',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          FilledButton.tonal(
            onPressed: () => ref.invalidate(callHistoryProvider),
            child: const Text('Повторить'),
          ),
        ],
      ),
    );
  }
}
