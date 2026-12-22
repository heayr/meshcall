import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'src/auth_controller.dart';
import 'src/pb.dart';
import 'src/router.dart';
import 'src/theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Сессия восстанавливается из SharedPreferences до первого кадра.
  final pb = await createPocketBase();
  runApp(
    ProviderScope(
      overrides: [pocketBaseProvider.overrideWithValue(pb)],
      child: const MeshcallApp(),
    ),
  );
}

class MeshcallApp extends ConsumerWidget {
  const MeshcallApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final router = ref.watch(routerProvider);
    // При смене auth-статуса пересчитываем redirect.
    ref.listen(authControllerProvider, (prev, next) {
      if (prev?.status != next.status) router.refresh();
    });
    return MaterialApp.router(
      title: 'Meshcall',
      debugShowCheckedModeBanner: false,
      theme: buildLightTheme(),
      darkTheme: buildDarkTheme(),
      themeMode: ThemeMode.system,
      routerConfig: router,
    );
  }
}