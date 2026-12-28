import 'dart:async';

import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'calls_provider.dart';
import 'router.dart';
import 'sound_settings.dart';

/// FCM: токен устройства для пуш-уведомлений о звонках и сообщениях.
///
/// Токен сохраняется в поле `fcm_token` записи пользователя в PocketBase —
/// оттуда его берёт серверный пуш-сервис на VPS при создании записи `calls`
/// или `messages`.
final fcmProvider = Provider<FcmController>((ref) {
  final controller = FcmController(ref.read(pocketBaseProvider));
  // Настройки звуков читаются в момент показа уведомления (не кэшируются).
  controller.soundSettings = () => ref.read(soundSettingsProvider);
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
  // Тап по уведомлению о новом сообщении — открыть этот чат.
  controller.onOpenChat = (chatId) {
    if (chatId.isEmpty) return;
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    ref.read(routerProvider).push('/chat/$chatId');
  };
  // Тап по уведомлению о голосовом канале — открыть экран канала.
  controller.onOpenVoice = (channelId, chatId) {
    if (channelId.isEmpty) return;
    if (ref.read(authControllerProvider).status != AuthStatus.active) return;
    ref.read(routerProvider).push('/voice/$channelId');
  };
  ref.onDispose(controller.dispose);
  return controller;
});

class FcmController {
  FcmController(this._pb);

  final PocketBase _pb;
  final FlutterLocalNotificationsPlugin _notifications =
      FlutterLocalNotificationsPlugin();

  bool _registered = false;
  String? _registeredFor;
  bool _listenersAttached = false;
  bool _initialChecked = false;
  bool _notificationsReady = false;
  StreamSubscription<String>? _refreshSub;
  StreamSubscription<RemoteMessage>? _openedSub;
  StreamSubscription<RemoteMessage>? _messageSub;

  /// Каналы локальных уведомлений (Android).
  static const _messagesChannelId = 'meshcall_messages';
  static const _messagesChannelName = 'Сообщения';
  static const _callsChannelId = 'meshcall_calls';
  static const _callsChannelName = 'Звонки';

  /// Есть ли push-разрешение и сохранён ли токен — сбрасывается при выходе.
  void reset() {
    _registered = false;
    _registeredFor = null;
    _initialChecked = false;
    _refreshSub?.cancel();
    _refreshSub = null;
    _openedSub?.cancel();
    _openedSub = null;
    _messageSub?.cancel();
    _messageSub = null;
    _listenersAttached = false;
  }

  /// Обработка открытия приложения по уведомлению (вызывает провайдер).
  void Function(String chatId, String callId)? onOpenCall;

  /// Тап по уведомлению о сообщении: открыть чат [chatId].
  void Function(String chatId)? onOpenChat;

  /// Тап по уведомлению о голосовом канале: открыть канал [channelId].
  void Function(String channelId, String chatId)? onOpenVoice;

  /// Текущие настройки звуков (тихие часы, выбранные звуки).
  SoundSettings Function()? soundSettings;

  void dispose() {
    _refreshSub?.cancel();
    _openedSub?.cancel();
    _messageSub?.cancel();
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
      await _initNotifications();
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

  /// Локальные уведомления (только Android): каналы для сообщений и звонков.
  /// Нужны, когда приложение на переднем плане: FCM сам уведомление не
  /// показывает, а мы показываем его со звуком в шторке.
  Future<void> _initNotifications() async {
    if (_notificationsReady) return;
    if (defaultTargetPlatform != TargetPlatform.android) return;
    try {
      await _notifications.initialize(
        settings: const InitializationSettings(
          android: AndroidInitializationSettings('@mipmap/ic_launcher'),
        ),
        onDidReceiveNotificationResponse: _onNotificationTap,
      );
      final android = _notifications
          .resolvePlatformSpecificImplementation<
            AndroidFlutterLocalNotificationsPlugin
          >();
      await android?.createNotificationChannel(
        const AndroidNotificationChannel(
          _messagesChannelId,
          _messagesChannelName,
          description: 'Уведомления о новых сообщениях Meshcall',
          importance: Importance.high,
          playSound: true,
          enableVibration: true,
        ),
      );
      await android?.createNotificationChannel(
        const AndroidNotificationChannel(
          _callsChannelId,
          _callsChannelName,
          description: 'Уведомления о входящих звонках Meshcall',
          importance: Importance.high,
          // Звук звонка — рингтон приложения (см. IncomingCallLayer).
          playSound: false,
        ),
      );
      _notificationsReady = true;
    } catch (e) {
      debugPrint('fcm: локальные уведомления недоступны: $e');
    }
  }

  /// Тап по локальному уведомлению (приложение было живо).
  void _onNotificationTap(NotificationResponse response) {
    final payload = response.payload ?? '';
    final sep = payload.indexOf('|');
    if (sep <= 0) return;
    final kind = payload.substring(0, sep);
    final rest = payload.substring(sep + 1);
    if (rest.isEmpty) return;
    if (kind == 'chat') {
      onOpenChat?.call(rest);
    } else if (kind == 'call') {
      final parts = rest.split('|');
      onOpenCall?.call(parts[0], parts.length > 1 ? parts[1] : '');
    } else if (kind == 'voice') {
      final parts = rest.split('|');
      onOpenVoice?.call(parts[0], parts.length > 1 ? parts[1] : '');
    }
  }

  /// Тап по уведомлению из фона/шторки при живом процессе.
  void _attachListeners() {
    if (_listenersAttached) return;
    _listenersAttached = true;
    _openedSub = FirebaseMessaging.onMessageOpenedApp.listen(_handleMessage);
    // Приложение на переднем плане: FCM не показывает уведомление сам —
    // показываем локальное со звуком, чтобы оно попало в шторку.
    _messageSub = FirebaseMessaging.onMessage.listen(_onForegroundMessage);
  }

  /// Уведомление пришло, пока приложение открыто (передний план).
  Future<void> _onForegroundMessage(RemoteMessage message) async {
    final type = message.data['type'];
    final chatId = (message.data['chat'] ?? '').toString();
    if (chatId.isEmpty) return;
    // Тихие часы: уведомления без звука; иначе — выбранный звук уведомления.
    final settings = soundSettings?.call() ?? const SoundSettings();
    final quiet = settings.isQuietAt(DateTime.now());
    final AndroidNotificationSound? sound = quiet || settings.notifySound == null
        ? null
        : RawResourceAndroidNotificationSound(settings.notifySound!);
    if (type == 'new_message') {
      await _showLocalNotification(
        id: chatId.hashCode & 0x7fffffff,
        channelId: _messagesChannelId,
        channelName: _messagesChannelName,
        title: message.notification?.title ?? 'Новое сообщение',
        body: message.notification?.body ?? '',
        payload: 'chat|$chatId',
        playSound: !quiet,
        sound: sound,
      );
    } else if (type == 'voice_channel') {
      final channelId = (message.data['channel'] ?? '').toString();
      if (channelId.isEmpty) return;
      await _showLocalNotification(
        id: channelId.hashCode & 0x7fffffff,
        channelId: _messagesChannelId,
        channelName: _messagesChannelName,
        title: message.notification?.title ?? 'Голосовой канал',
        body: message.notification?.body ?? '',
        payload: 'voice|$channelId|$chatId',
        playSound: !quiet,
        sound: sound,
      );
    } else if (type == 'incoming_call') {
      final callId = (message.data['call'] ?? '').toString();
      await _showLocalNotification(
        id: 424242,
        channelId: _callsChannelId,
        channelName: _callsChannelName,
        title: message.notification?.title ?? 'Входящий звонок',
        body: message.notification?.body ?? '',
        payload: 'call|$chatId|$callId',
        playSound: false,
      );
    }
  }

  Future<void> _showLocalNotification({
    required int id,
    required String channelId,
    required String channelName,
    required String title,
    required String body,
    required String payload,
    required bool playSound,
    AndroidNotificationSound? sound,
  }) async {
    if (defaultTargetPlatform != TargetPlatform.android) return;
    await _initNotifications();
    if (!_notificationsReady) return;
    try {
      await _notifications.show(
        id: id,
        title: title,
        body: body,
        notificationDetails: NotificationDetails(
          android: AndroidNotificationDetails(
            channelId,
            channelName,
            importance: Importance.high,
            priority: Priority.high,
            playSound: playSound,
            enableVibration: playSound,
            sound: sound,
            visibility: NotificationVisibility.public,
          ),
        ),
        payload: payload,
      );
    } catch (e) {
      debugPrint('fcm: не удалось показать уведомление: $e');
    }
  }

  void _handleMessage(RemoteMessage message) {
    final type = message.data['type'];
    final chatId = (message.data['chat'] ?? '').toString();
    if (type == 'incoming_call') {
      final callId = (message.data['call'] ?? '').toString();
      if (chatId.isEmpty && callId.isEmpty) return;
      debugPrint('fcm: tap incoming_call chat=$chatId call=$callId');
      onOpenCall?.call(chatId, callId);
    } else if (type == 'new_message') {
      if (chatId.isEmpty) return;
      debugPrint('fcm: tap new_message chat=$chatId');
      onOpenChat?.call(chatId);
    } else if (type == 'voice_channel') {
      final channelId = (message.data['channel'] ?? '').toString();
      if (channelId.isEmpty) return;
      debugPrint('fcm: tap voice_channel channel=$channelId');
      onOpenVoice?.call(channelId, chatId);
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
