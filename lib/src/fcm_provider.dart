import 'dart:async';

import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';

/// FCM: токен устройства для пуш-уведомлений о входящих звонках.
///
/// Токен сохраняется в поле `fcm_token` записи пользователя в PocketBase —
/// оттуда его берёт серверный пуш-сервис на VPS при создании записи `calls`.
final fcmProvider = Provider<FcmController>((ref) {
  return FcmController(ref.read(pocketBaseProvider));
});

class FcmController {
  FcmController(this._pb);

  final PocketBase _pb;
  bool _registered = false;
  StreamSubscription<String>? _refreshSub;

  /// Идемпотентная регистрация: безопасно вызывать при каждом входе.
  /// Порядок: разрешение на уведомления → токен → сохранение в PB.
  Future<void> register() async {
    // FCM доступен только на Android (см. main.dart).
    if (defaultTargetPlatform != TargetPlatform.android) return;
    if (_registered || !_pb.authStore.isValid) return;
    try {
      final settings = await FirebaseMessaging.instance.requestPermission();
      if (settings.authorizationStatus == AuthorizationStatus.denied) {
        debugPrint('fcm: пользователь запретил уведомления');
        return;
      }
      // Для серверного пуша через FCM HTTP v1 нужен классический токен;
      // новый register()/onRegistered — это FID-доставка (иной механизм).
      // ignore: deprecated_member_use
      final token = await FirebaseMessaging.instance.getToken();
      if (token == null || token.isEmpty) {
        debugPrint('fcm: токен пуст (нет Play Services?)');
        return;
      }
      await _saveToken(token);
      _registered = true;
      // Токен может перевыпускаться системой — пересохраняем.
      // ignore: deprecated_member_use
      final refresh = FirebaseMessaging.instance.onTokenRefresh;
      _refreshSub ??= refresh.listen(_saveToken);
    } catch (e) {
      debugPrint('fcm: регистрация не удалась: $e');
    }
  }

  Future<void> _saveToken(String token) async {
    if (!_pb.authStore.isValid) return;
    try {
      await _pb
          .collection('users')
          .update(_pb.authStore.record!.id, body: {'fcm_token': token});
      debugPrint('fcm: токен сохранён в PocketBase');
    } catch (e) {
      debugPrint('fcm: не удалось сохранить токен: $e');
    }
  }
}
