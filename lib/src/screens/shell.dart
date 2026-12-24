import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../responsive.dart';

/// Оболочка приложения: нижняя NavigationBar на телефоне,
/// NavigationRail на широких экранах (десктоп).
/// Оверлей входящего вызова — глобальный (см. IncomingCallLayer в main.dart),
/// поэтому виден и поверх экранов чата/звонка.
class MeshcallShell extends ConsumerWidget {
  const MeshcallShell({super.key, required this.navigationShell});

  final StatefulNavigationShell navigationShell;

  static const _destinations = [
    (Icons.forum_rounded, Icons.forum_outlined, 'Чаты'),
    (Icons.people_rounded, Icons.people_outline, 'Контакты'),
    (Icons.call_rounded, Icons.call_outlined, 'Звонки'),
    (Icons.settings_rounded, Icons.settings_outlined, 'Настройки'),
  ];

  void _go(int index) => navigationShell.goBranch(
    index,
    initialLocation: index == navigationShell.currentIndex,
  );

  @override
  Widget build(BuildContext context, WidgetRef ref) {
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
}
