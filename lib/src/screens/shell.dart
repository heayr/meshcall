import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../calls_provider.dart';
import '../chats_provider.dart';
import '../models.dart';
import '../pb.dart';
import '../responsive.dart';
import '../widgets/avatar.dart';

/// Оболочка приложения: нижняя NavigationBar на телефоне,
/// NavigationRail на широких экранах (десктоп).
/// Поверх — оверлей входящего вызова (сигнализация через realtime).
class MeshcallShell extends ConsumerWidget {
  const MeshcallShell({super.key, required this.navigationShell});

  final StatefulNavigationShell navigationShell;

  static const _destinations = [
    (Icons.forum_rounded, Icons.forum_outlined, 'Чаты'),
    (Icons.people_rounded, Icons.people_outline, 'Контакты'),
    (Icons.call_rounded, Icons.call_outlined, 'Звонки'),
    (Icons.settings_rounded, Icons.settings_outlined, 'Настройки'),
  ];

  static const _endRed = Color(0xFFE53935);

  void _go(int index) => navigationShell.goBranch(
    index,
    initialLocation: index == navigationShell.currentIndex,
  );

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Stack(
      children: [
        _shellBody(),
        // Входящий вызов — поверх оболочки (нижняя зона большого пальца).
        if (ref.watch(callsProvider).incoming != null)
          _incomingOverlay(context, ref),
      ],
    );
  }

  Widget _shellBody() {
    final index = navigationShell.currentIndex;
    return LayoutBuilder(
      builder: (context, constraints) {
        if (isWide(context)) {
          return Scaffold(
            body: Row(
              children: [
                NavigationRail(
                  selectedIndex: index,
                  onDestinationSelected: _go,
                  labelType: NavigationRailLabelType.all,
                  destinations: [
                    for (var i = 0; i < _destinations.length; i++)
                      NavigationRailDestination(
                        icon: Icon(
                          i == index
                              ? _destinations[i].$1
                              : _destinations[i].$2,
                        ),
                        label: Text(_destinations[i].$3),
                      ),
                  ],
                ),
                const VerticalDivider(width: 1),
                Expanded(child: navigationShell),
              ],
            ),
          );
        }
        return Scaffold(
          body: navigationShell,
          bottomNavigationBar: NavigationBar(
            selectedIndex: index,
            onDestinationSelected: _go,
            destinations: [
              for (var i = 0; i < _destinations.length; i++)
                NavigationDestination(
                  icon: Icon(
                    i == index ? _destinations[i].$1 : _destinations[i].$2,
                  ),
                  label: _destinations[i].$3,
                ),
            ],
          ),
        );
      },
    );
  }

  /// Карточка входящего вызова: аватар, имя, «Отклонить» / «Ответить».
  Widget _incomingOverlay(BuildContext context, WidgetRef ref) {
    final call = ref.watch(callsProvider).incoming!;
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
                      const SizedBox(width: 12),
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: () {
                            context.push('/call/${call.chatId}');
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
