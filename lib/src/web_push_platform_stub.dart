import 'dart:async';

/// Stub-реализация для не-web платформ (Android, desktop).
///
/// Здесь нет `dart:js_interop`/`package:web`, поэтому весь web-only код
/// изолирован в [web_push_platform_web.dart] и подключается условным
/// импортом. На Android/desktop контроллер просто ничего не делает — там
/// работает FCM (Android) или ничего не нужно (desktop).
class WebPushPlatform {
  // PocketBase нужен только web-реализации; стаб его не использует.
  WebPushPlatform(Object pb);

  /// Колбэки тапов по уведомлениям (web-реализация их использует).
  void Function(String chatId, String callId)? onOpenCall;
  void Function(String chatId)? onOpenChat;
  void Function(String channelId, String chatId)? onOpenVoice;

  Future<void> register() async {}


  void reset() {}

  void dispose() {}

  /// Тап по уведомлению при открытом приложении: на не-web не приходит.
  void handleNotificationTap(Map<String, dynamic> data) {}
}
