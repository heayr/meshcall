import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../auth_controller.dart';
import 'home_placeholder.dart';
import 'login_screen.dart';
import 'pending_screen.dart';
import 'register_screen.dart';

/// Переключение экранов по auth-состоянию (go_router — следующим инкрементом).
class AuthGate extends ConsumerStatefulWidget {
  const AuthGate({super.key});

  @override
  ConsumerState<AuthGate> createState() => _AuthGateState();
}

class _AuthGateState extends ConsumerState<AuthGate> {
  bool _showRegister = false;

  @override
  Widget build(BuildContext context) {
    final auth = ref.watch(authControllerProvider);
    final page = switch (auth.status) {
      AuthStatus.unknown => const _Splash(),
      AuthStatus.unauthenticated => _showRegister
          ? RegisterScreen(onBack: () => setState(() => _showRegister = false))
          : LoginScreen(onOpenRegister: () => setState(() => _showRegister = true)),
      AuthStatus.pending => const PendingScreen(),
      AuthStatus.active => const HomePlaceholder(),
    };
    return page;
  }
}

class _Splash extends StatelessWidget {
  const _Splash();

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
