import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import 'auth_controller.dart';
import 'screens/call_screen.dart';
import 'screens/chat_screen.dart';
import 'screens/chats_tab.dart';
import 'screens/contacts_tab.dart';
import 'screens/founder_screen.dart';
import 'screens/login_screen.dart';
import 'screens/pending_screen.dart';
import 'screens/placeholders.dart';
import 'screens/register_screen.dart';
import 'screens/settings_tab.dart';
import 'screens/shell.dart';
import 'screens/voice_screen.dart';
import 'responsive.dart';

/// Маршруты: auth-страницы и оболочка с 4 вкладками.
/// Redirect реагирует на auth-состояние; MeshcallApp вызывает refresh()
/// при его изменении.
final routerProvider = Provider<GoRouter>((ref) {
  return GoRouter(
    initialLocation: '/',
    redirect: (context, state) {
      final auth = ref.read(authControllerProvider);
      final loc = state.matchedLocation;
      switch (auth.status) {
        case AuthStatus.unknown:
          return loc == '/splash' ? null : '/splash';
        case AuthStatus.unauthenticated:
          return (loc == '/login' || loc == '/register') ? null : '/login';
        case AuthStatus.pending:
          return loc == '/pending' ? null : '/pending';
        case AuthStatus.active:
          const authPages = {'/', '/splash', '/login', '/register', '/pending'};
          return authPages.contains(loc) ? '/chats' : null;
      }
    },
    routes: [
      GoRoute(path: '/splash', builder: (_, _) => const SplashScreen()),
      GoRoute(path: '/login', builder: (_, _) => const LoginScreen()),
      GoRoute(path: '/register', builder: (_, _) => const RegisterScreen()),
      GoRoute(path: '/pending', builder: (_, _) => const PendingScreen()),
      // Экран чата — поверх оболочки (без нижней панели).
      GoRoute(
        path: '/chat/:id',
        builder: (_, state) => ChatScreen(chatId: state.pathParameters['id']!),
      ),
      // Панель основателя — поверх оболочки (заявки и права can_invite).
      GoRoute(path: '/founder', builder: (_, _) => const FounderScreen()),
      // Экран звонка — поверх оболочки.
      GoRoute(
        path: '/call/:chatId',
        builder: (_, state) =>
            CallScreen(chatId: state.pathParameters['chatId']!),
      ),
      // Экран голосового канала группы — поверх оболочки.
      GoRoute(
        path: '/voice/:channelId',
        builder: (_, state) =>
            VoiceScreen(channelId: state.pathParameters['channelId']!),
      ),
      StatefulShellRoute.indexedStack(
        builder: (_, _, navigationShell) =>
            MeshcallShell(navigationShell: navigationShell),
        branches: [
          StatefulShellBranch(
            routes: [
              GoRoute(
                path: '/chats',
                builder: (_, _) => const ChatsTab(),
                // Десктоп (широкий экран): чат — внутри вкладки, 2-панель
                // с рельсом. Узкий экран сюда не заходит (push /chat/:id).
                routes: [
                  GoRoute(
                    path: ':id',
                    builder: (context, state) => isWide(context)
                        ? ChatsTab(chatId: state.pathParameters['id'])
                        : const ChatsTab(),
                  ),
                ],
              ),
            ],
          ),
          StatefulShellBranch(
            routes: [
              GoRoute(
                path: '/contacts',
                builder: (_, _) => const ContactsTab(),
              ),
            ],
          ),
          StatefulShellBranch(
            routes: [
              GoRoute(path: '/calls', builder: (_, _) => const CallsTab()),
            ],
          ),
          StatefulShellBranch(
            routes: [
              GoRoute(
                path: '/settings',
                builder: (_, _) => const SettingsTab(),
              ),
            ],
          ),
        ],
      ),
    ],
  );
});

/// Splash: пока статус сессии не определён (restore с сервера).
class SplashScreen extends StatelessWidget {
  const SplashScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      body: Center(
        child: Column(
          mainAxisAlignment: .center,
          spacing: 16,
          children: [
            const CircularProgressIndicator(),
            Text('Meshcall', style: theme.textTheme.titleLarge),
          ],
        ),
      ),
    );
  }
}
