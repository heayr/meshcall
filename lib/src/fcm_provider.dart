import 'dart:async';

import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'calls_provider.dart';
import 'router.dart';

/// FCM: токен устройства для пуш-уведомлений о входящих звонках.
///
/// Токен сохраняется в поле `fcm_token` записи пользователя в PocketBase —
/// оттуда его берёт серверный пуш-сервис на VPS при создании записи `calls`.
final fcmProvider = Provider<FcmController>((ref) {
  final controller = FcmController(ref.read(pocketBaseProvider));
  // Тап по уведомлению о входящем звонке: показать входящий вызов, если он
  // ещё актуален (ringing/accepted), иначе открыть чат.
  controller.onOpenCall = (chatId, callId) async {
    if (chatId.isEmpty) return;
    final handled = await ref
        .read(callsProvider.notifier)
        .openFromNotification(chatId: chatId, callId: callId);
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    final router = ref.read(routerProvider);
    // Актуальный вызов — сразу экран звонка (там «Ответить»/«Отклонить»);
    // уже завершённый — просто открыть чат.
    router.push(handled ? '/call/$chatId' : '/chat/$chatId');
  };
  ref.onDispose(controller.dispose);
  return controller;
});

class FcmController {
  FcmController(this._pb);

  final PocketBase _pb;
  bool _registered = false;
  String? _registeredFor;
  bool _listenersAttached = false;
  bool _initialChecked = false;
  StreamSubscription<String>? _refreshSub;
  StreamSubscription<RemoteMessage>? _openedSub;

  /// Есть ли push-разрешение и сохранён ли токен — сбрасывается при выходе.
  void reset() {
    _registered = false;
    _registeredFor = null;
    _initialChecked = false;
    _refreshSub?.cancel();
    _refreshSub = null;
  }

  /// Обработка открытия приложения по уведомлению (вызывает провайдер).
  void Function(String chatId, String callId)? onOpenCall;

  void dispose() {
    _refreshSub?.cancel();
    _openedSub?.cancel();
  }

  /// Идемпотентная регистрация: безопасно вызывать при каждом входе.
  /// Порядок: разрешение на уведомления → токен → сохранение в PB.
  Future<void> register() async {
    // FCM доступен только на Android (см. main.dart).
    if (defaultTargetPlatform != TargetPlatform.android) return;
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty || !_pb.authStore.isValid) return;
    if (_registered && _registeredFor == myId) return;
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
      _registeredFor = myId;
      // Токен может перевыпускаться системой — пересохраняем.
      // ignore: deprecated_member_use
      final refresh = FirebaseMessaging.instance.onTokenRefresh;
      _refreshSub ??= refresh.listen(_saveToken);
      _attachListeners();
      if (!_initialChecked) {
        _initialChecked = true;
        // Холодный старт по тапу на уведомление (приложение было убито).
        final initial = await FirebaseMessaging.instance.getInitialMessage();
        if (initial != null) _handleMessage(initial);
      }
    } catch (e) {
      debugPrint('fcm: регистрация не удалась: $e');
    }
  }

  /// Тап по уведомлению из фона/шторки при живом процессе.
  void _attachListeners() {
    if (_listenersAttached) return;
    _listenersAttached = true;
    _openedSub = FirebaseMessaging.onMessageOpenedApp.listen(_handleMessage);
  }

  void _handleMessage(RemoteMessage message) {
    if (message.data['type'] != 'incoming_call') return;
    final chatId = (message.data['chat'] ?? '').toString();
    final callId = (message.data['call'] ?? '').toString();
    if (chatId.isEmpty && callId.isEmpty) return;
    debugPrint('fcm: tap incoming_call chat=$chatId call=$callId');
    onOpenCall?.call(chatId, callId);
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
