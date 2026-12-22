import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'src/auth_controller.dart';
import 'src/pb.dart';
import 'src/screens/auth_gate.dart';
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

class MeshcallApp extends StatelessWidget {
  const MeshcallApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Meshcall',
      debugShowCheckedModeBanner: false,
      theme: buildLightTheme(),
      darkTheme: buildDarkTheme(),
      themeMode: ThemeMode.system,
      home: const AuthGate(),
    );
  }
}
