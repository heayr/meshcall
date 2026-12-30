import 'dart:async';
import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';
import 'package:pocketbase/pocketbase.dart';
import 'package:web/web.dart' as web;

/// VAPID public key (base64url) для applicationServerKey при подписке.
const String kVapidPublicKey =
    'BJFWGpE3i9x2peQQf7G1uqFkzJbURj8VwTuomnxAYlnq0ylmsPEHi5Ny-sfG_-qAoY97wyDL3J63e4xmSiz3tqk';

/// Web-реализация контроллера Web Push (VAPID) для PWA.
///
/// Использует `dart:js_interop` и `package:web`, которые доступны только
/// на web — поэтому этот файл подключается условным импортом из
/// [web_push_provider.dart] и не компилируется на Android/desktop.
class WebPushPlatform {
  WebPushPlatform(this._pb);

  final PocketBase _pb;

  String? _registeredFor;

  void Function(web.MessageEvent)? _swMessageListener;

  /// Заполняются фасадом [web_push_provider.dart].
  void Function(String chatId, String callId)? onOpenCall;
  void Function(String chatId)? onOpenChat;
  void Function(String channelId, String chatId)? onOpenVoice;

  /// Идемпотентная регистрация: безопасно вызывать при каждом входе.
  Future<void> register() async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty || !_pb.authStore.isValid) return;
    if (_registeredFor == myId) return;
    try {
      // 1. Service worker (sw.js лежит рядом с index.html).
      final reg = await web.window.navigator.serviceWorker
          .register('sw.js'.toJS)
          .toDart;
      debugPrint('webpush: sw зарегистрирован (scope=${reg.scope})');

      // 2. Разрешение на уведомления (требует жеста пользователя в Safari —
      //    вызываем из обработчика входа, не из таймера).
      final permission = await web.Notification.requestPermission().toDart;
      if (permission != 'granted') {
        debugPrint('webpush: пользователь запретил уведомления ($permission)');
        return;
      }

      // 3. Подписка с VAPID-ключом сервера.
      final appServerKey = _urlBase64ToUint8Array(kVapidPublicKey);
      final sub = await reg.pushManager
          .subscribe(
            web.PushSubscriptionOptionsInit(
              userVisibleOnly: true,
              applicationServerKey: appServerKey,
            ),
          )
          .toDart;

      // 4. Сохраняем subscription в PocketBase (поле web_push_subscription).
      final json = _subscriptionToJson(sub);
      await _pb.collection('users').update(myId, body: {
        'web_push_subscription': jsonEncode(json),
      });
      _registeredFor = myId;
      debugPrint('webpush: подписка сохранена (${sub.endpoint})');

      // 5. Слушаем тапы по уведомлениям из sw.js (приложение открыто).
      _attachSwListener();
    } catch (e) {
      debugPrint('webpush: регистрация не удалась: $e');
    }
  }

  void reset() {
    _registeredFor = null;
  }

  void dispose() {
    _removeSwListener();
  }

  /// Тап по уведомлению при открытом приложении: sw.js шлёт postMessage.
  void _attachSwListener() {
    if (_swMessageListener != null) return;
    final listener = _swMessageListener = (web.MessageEvent event) {
      final data = event.data;
      if (data == null) return;
      final obj = data as JSObject?;
      if (obj == null) return;
      if (obj.has('type') &&
          obj['type'].toString() == 'meshcall-notification-tap') {
        handleNotificationTap(_jsObjectToMap(obj));
      }
    };
    web.window.addEventListener('message', listener.toJS);
  }

  void _removeSwListener() {
    if (_swMessageListener != null) {
      web.window.removeEventListener('message', _swMessageListener!.toJS);
      _swMessageListener = null;
    }
  }

  Map<String, dynamic> _jsObjectToMap(JSObject obj) {
    final out = <String, dynamic>{};
    for (final key in ['type', 'chat', 'call', 'channel']) {
      if (obj.has(key)) {
        out[key] = obj[key].toString();
      }
    }
    return out;
  }

  /// PushSubscription → plain JSON для сервера.
  Map<String, dynamic> _subscriptionToJson(web.PushSubscription sub) {
    return {
      'endpoint': sub.endpoint,
      'keys': {
        'p256dh': _arrayBufferToBase64Url(sub.getKey('p256dh')),
        'auth': _arrayBufferToBase64Url(sub.getKey('auth')),
      },
    };
  }

  String _arrayBufferToBase64Url(JSObject? buf) {
    if (buf == null) return '';
    final bytes = (buf as JSArrayBuffer).toDart.asUint8List();
    return base64Url.encode(bytes);
  }

  /// VAPID public key (base64url) → Uint8Array для applicationServerKey.
  JSUint8Array _urlBase64ToUint8Array(String key) {
    var b64 = key.replaceAll('-', '+').replaceAll('_', '/');
    final pad = b64.length % 4;
    if (pad != 0) b64 += '=' * (4 - pad);
    final raw = base64.decode(b64);
    return Uint8List.fromList(raw).toJS;
  }

  /// Обработка тапа по уведомлению — вызывается из sw.js через postMessage.
  void handleNotificationTap(Map<String, dynamic> data) {
    final type = (data['type'] ?? '').toString();
    if (type == 'incoming_call') {
      onOpenCall?.call(
        (data['chat'] ?? '').toString(),
        (data['call'] ?? '').toString(),
      );
    } else if (type == 'new_message') {
      onOpenChat?.call((data['chat'] ?? '').toString());
    } else if (type == 'voice_channel') {
      onOpenVoice?.call(
        (data['channel'] ?? '').toString(),
        (data['chat'] ?? '').toString(),
      );
    }
  }
}
