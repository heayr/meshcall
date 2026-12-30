import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

// Условный импорт: на web (dart:js_interop доступен) — реальная реализация,
// на Android/desktop — no-op стаб. Так package:web не компилируется там, где
// dart:js_interop недоступен (Flutter 3.50.4 / AOT).
import 'web_push_platform_stub.dart'
    if (dart.library.js_interop) 'web_push_platform_web.dart';

import 'auth_controller.dart';
import 'router.dart';

/// Web Push (VAPID) для PWA — основной путь на iPhone/iPad, где нет FCM.
///
/// Поток: регистрируем service worker → просим разрешение → подписываемся
/// через pushManager с VAPID-ключом сервера → сохраняем subscription JSON в
/// поле `web_push_subscription` записи пользователя в PocketBase. Оттуда его
/// берёт token_server.py (webpush.py) и шлёт зашифрованный пуш.
///
/// На Android неактивен (там работает FCM). На desktop — тоже.

final webPushProvider = Provider<WebPushController>((ref) {
  final controller = WebPushController(ref.read(pocketBaseProvider));
  // Тап по уведомлению о входящем звонке — показать карточку вызова.
  controller.onOpenCall = (chatId, callId) {
    if (chatId.isEmpty && callId.isEmpty) return;
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    final router = ref.read(routerProvider);
    router.push(chatId.isNotEmpty ? '/call/$chatId' : '/call/$callId');
  };
  // Тап по уведомлению о сообщении — открыть чат.
  controller.onOpenChat = (chatId) {
    if (chatId.isEmpty) return;
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    ref.read(routerProvider).push('/chat/$chatId');
  };
  // Тап по уведомлению о голосовом канале — открыть канал.
  controller.onOpenVoice = (channelId, chatId) {
    if (channelId.isEmpty) return;
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    ref.read(routerProvider).push('/voice/$channelId');
  };
  ref.onDispose(controller.dispose);
  return controller;
});

/// Публичный API контроллера. Реализация — в условно импортируемых файлах:
/// web-версия делает всю JS-работу, стаб на Android/desktop ничего не делает.
class WebPushController {
  WebPushController(this._pb) : _impl = WebPushPlatform(_pb) {
    _impl.onOpenCall = (chatId, callId) => onOpenCall?.call(chatId, callId);
    _impl.onOpenChat = (chatId) => onOpenChat?.call(chatId);
    _impl.onOpenVoice = (channelId, chatId) =>
        onOpenVoice?.call(channelId, chatId);
  }

  final PocketBase _pb;
  final WebPushPlatform _impl;

  void Function(String chatId, String callId)? onOpenCall;
  void Function(String chatId)? onOpenChat;
  void Function(String channelId, String chatId)? onOpenVoice;

  /// Только web. На других платформах — no-op.
  bool get _supported => kIsWeb;

  void reset() {
    if (!_supported) return;
    _impl.reset();
  }

  void dispose() {
    _impl.dispose();
  }

  /// Идемпотентная регистрация: безопасно вызывать при каждом входе.
  Future<void> register() async {
    if (!_supported) return;
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty || !_pb.authStore.isValid) return;
    await _impl.register();
  }

  /// Тап по уведомлению при открытом приложении: sw.js шлёт postMessage.
  void handleNotificationTap(Map<String, dynamic> data) {
    _impl.handleNotificationTap(data);
  }
}
