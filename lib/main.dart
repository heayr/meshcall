import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'src/auth_controller.dart';
import 'src/fcm_provider.dart';
import 'src/pb.dart';
import 'src/router.dart';
import 'src/theme.dart';
import 'src/web_push_provider.dart';
import 'src/widgets/incoming_call_layer.dart';

/// Фоновые сообщения (приложение свёрнуто/убито): система сама показывает
/// уведомление из notification-блока; здесь — только лог для отладки.
@pragma('vm:entry-point')
Future<void> firebaseMessagingBackgroundHandler(RemoteMessage message) async {
  debugPrint('fcm: фоновое сообщение ${message.messageId}');
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // FCM работает только на Android; на desktop Firebase не инициализируется.
  if (defaultTargetPlatform == TargetPlatform.android) {
    // Конфиг Android берётся из google-services.json автоматически.
    await Firebase.initializeApp();
    FirebaseMessaging.onBackgroundMessage(firebaseMessagingBackgroundHandler);
  }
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
    // При смене auth-статуса пересчитываем redirect; при входе —
    // регистрируем пуш-подписки (FCM на Android, Web Push на web/iOS PWA).
    ref.listen(authControllerProvider, (prev, next) {
      if (prev?.status != next.status) {
        router.refresh();
        if (next.status == AuthStatus.active) {
          ref.read(fcmProvider).register();
          ref.read(webPushProvider).register();
        } else {
          // Выход/смена статуса: подписки нужно будет заново привязать к
          // аккаунту при следующем входе.
          ref.read(fcmProvider).reset();
          ref.read(webPushProvider).reset();
        }
      }
    });
    return MaterialApp.router(
      title: 'Meshcall',
      debugShowCheckedModeBanner: false,
      theme: buildLightTheme(),
      darkTheme: buildDarkTheme(),
      themeMode: ref.watch(themeModeProvider),
      routerConfig: router,
      // Глобальный слой над всеми маршрутами: карточка входящего вызова
      // с рингтоном (видна и внутри открытого чата/звонка).
      builder: (context, child) =>
          IncomingCallLayer(child: child ?? const SizedBox.shrink()),
    );
  }
}
