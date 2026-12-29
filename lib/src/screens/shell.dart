import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../responsive.dart';
import '../update_flow.dart';
import '../widgets/call_mini_banner.dart';
import '../widgets/voice_mini_panel.dart';

/// Оболочка приложения: нижняя NavigationBar на телефоне,
/// NavigationRail на широких экранах (десктоп).
/// Оверлей входящего вызова — глобальный (см. IncomingCallLayer в main.dart),
/// поэтому виден и поверх экранов чата/звонка.
/// Мини-баннер активного звонка (CallMiniBanner) позволяет вернуться к звонку
/// или завершить его, не выходя из вкладок — звонок живёт в фоне.
class MeshcallShell extends ConsumerStatefulWidget {
  const MeshcallShell({super.key, required this.navigationShell});

  final StatefulNavigationShell navigationShell;

  @override
  ConsumerState<MeshcallShell> createState() => _MeshcallShellState();
}

class _MeshcallShellState extends ConsumerState<MeshcallShell> {
  static const _destinations = [
    (Icons.forum_rounded, Icons.forum_outlined, 'Чаты'),
    (Icons.people_rounded, Icons.people_outline, 'Контакты'),
    (Icons.call_rounded, Icons.call_outlined, 'Звонки'),
    (Icons.settings_rounded, Icons.settings_outlined, 'Настройки'),
  ];

  @override
  void initState() {
    super.initState();
    // Автопроверка обновления после входа в приложение (и при восстановлении
    // сессии при запуске): если вышла новая версия — предложим обновиться.
    // Диалог не чаще раза за запуск (см. _autoPromptShown в update_flow.dart).
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) maybeAutoUpdate(context);
    });
  }

  void _go(int index) => widget.navigationShell.goBranch(
    index,
    initialLocation: index == widget.navigationShell.currentIndex,
  );

  @override
  Widget build(BuildContext context) {
    final navigationShell = widget.navigationShell;
    final index = navigationShell.currentIndex;
    return LayoutBuilder(
      builder: (context, constraints) {
        if (isWide(context)) {
          return Scaffold(
            body: Column(
              children: [
                Expanded(
                  child: Row(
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
                ),
                const VoiceMiniPanel(),
                const CallMiniBanner(),
              ],
            ),
          );
        }
        return Scaffold(
          body: Column(
            children: [
              Expanded(child: navigationShell),
              const VoiceMiniPanel(),
              const CallMiniBanner(),
            ],
          ),
          bottomNavigationBar: NavigationBar(
            selectedIndex: index,
            onDestinationSelected: _go,
            destinations: [
              for (var i = 0; i < _destinations.length; i++)
                NavigationDestination(
                  icon: Icon(
                    i == index
                        ? _destinations[i].$1
                        : _destinations[i].$2,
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
