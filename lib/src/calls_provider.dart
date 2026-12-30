import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_background/flutter_background.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:livekit_client/livekit_client.dart';
import 'package:pocketbase/pocketbase.dart';
import 'package:permission_handler/permission_handler.dart';

import 'audio_devices.dart';
import 'auth_controller.dart';
import 'media_settings.dart';
import 'models.dart';

/// URL сервиса выдачи LiveKit-токенов (роут Traefik `/lk` на VPS).
const String kLkTokenUrl = 'https://ms.nologs.website/lk/token';

/// Параметры видео по выбранному качеству ('360p'/'460p'/'720p'/'1080p').
/// 460p — нестандартное, собирается вручную (между h360 и h540 пресетами).
VideoParameters videoParamsForQuality(String quality) {
  switch (quality) {
    case '360p':
      return VideoParametersPresets.h360_169;
    case '460p':
      return VideoParameters(
        dimensions: const VideoDimensions(816, 460),
        encoding: const VideoEncoding(maxBitrate: 600 * 1000, maxFramerate: 24),
      );
    case '1080p':
      return VideoParametersPresets.h1080_169;
    case '720p':
    default:
      return VideoParametersPresets.h720_169;
  }
}

/// Настройки захвата камеры с выбранным качеством и устройством.
CameraCaptureOptions cameraOptionsFor(MediaSettings settings) {
  return CameraCaptureOptions(
    deviceId: settings.cameraDeviceId,
    params: videoParamsForQuality(settings.videoQuality),
  );
}

/// Вызов из коллекции `calls` (сигнализация через PocketBase realtime).
class CallInfo {
  const CallInfo({
    required this.id,
    required this.chatId,
    required this.caller,
    required this.callee,
    required this.status,
    this.createdAt,
  });

  final String id;
  final String chatId;
  final String caller;
  final String callee;

  /// ringing | accepted | declined | ended.
  final String status;

  /// Момент создания записи (для TTL ringing).
  final DateTime? createdAt;

  factory CallInfo.fromRecord(RecordModel record) {
    final raw = record.getStringValue('created');
    return CallInfo(
      id: record.id,
      chatId: record.getStringValue('chat'),
      caller: record.getStringValue('caller'),
      callee: record.getStringValue('callee'),
      status: record.getStringValue('status'),
      createdAt: raw.isEmpty
          ? null
          : DateTime.tryParse(raw.replaceFirst(' ', 'T'))?.toUtc(),
    );
  }
}

/// Активная сессия LiveKit: комната + вызов.
class CallSession {
  CallSession(this.room, this.call);

  final Room room;
  final CallInfo call;
  final DateTime startedAt = DateTime.now();
}

class CallState {
  const CallState({
    this.incoming,
    this.outgoing,
    this.pending,
    this.session,
    this.connecting = false,
    this.error,
    this.warning,
  });

  /// Входящий вызов: я callee, статус ringing (оверлей в оболочке).
  final CallInfo? incoming;

  /// Исходящий вызов: я caller, статус ringing.
  final CallInfo? outgoing;

  /// Вызов в процессе подключения (после accepted, до установки сессии).
  final CallInfo? pending;

  /// Установленное соединение.
  final CallSession? session;
  final bool connecting;
  final String? error;

  /// Некритичное предупреждение (например, микрофон не опубликован) —
  /// показывается на экране звонка даже при установленном соединении.
  final String? warning;

  /// Вызов, относящийся к чату (для экрана звонка).
  CallInfo? callFor(String chatId) {
    final session = this.session;
    if (session != null && session.call.chatId == chatId) return session.call;
    final pending = this.pending;
    if (pending != null && pending.chatId == chatId) return pending;
    final outgoing = this.outgoing;
    if (outgoing != null && outgoing.chatId == chatId) return outgoing;
    final incoming = this.incoming;
    if (incoming != null && incoming.chatId == chatId) return incoming;
    return null;
  }
}

final callsProvider = NotifierProvider<CallsNotifier, CallState>(
  CallsNotifier.new,
);

class CallsNotifier extends Notifier<CallState> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  UnsubscribeFunc? _unsubscribe;
  CallSession? _session;
  bool _connecting = false;
  Timer? _ringTimer;

  /// Полное освобождение предыдущей комнаты (треки + disconnect + dispose).
  /// Новый звонок дожидается его завершения — иначе на Windows микрофон
  /// может остаться занятым старым звонком и не публиковаться.
  Future<void>? _teardown;

  /// Некритичное предупреждение медиа (например, микрофон не опубликован);
  /// переносится в CallState.warning при установке сессии.
  String? _mediaWarning;

  @override
  CallState build() {
    // Реагируем только на смену auth-статуса (busy/error не сбрасывают вызов).
    final status = ref.watch(authControllerProvider.select((s) => s.status));
    if (status != AuthStatus.active) {
      _ringTimer?.cancel();
      _endSession();
      return const CallState();
    }
    _setup();
    return const CallState();
  }

  void _setup() {
    _unsubscribe?.call();
    _unsubscribe = null;
    _pb
        .collection('calls')
        .subscribe('*', _onEvent)
        .then((unsubscribe) {
          _unsubscribe = unsubscribe;
          ref.onDispose(() => _unsubscribe?.call());
        })
        .catchError((_) {
          // Реалтайм недоступен — экраны работают, события придут при пересборке.
        });
    ref.onDispose(() => _ringTimer?.cancel());
    _loadPending();
  }

  /// Вызовы в статусе ringing на момент входа в приложение (например, после перезапуска).
  Future<void> _loadPending() async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return;
    try {
      final records = await _pb
          .collection('calls')
          .getFullList(
            filter: 'status="ringing" && (caller="$myId" || callee="$myId")',
          );
      final now = DateTime.now().toUtc();
      for (final record in records) {
        // Старый ringing (например, с прошлой сессии) не показываем —
        // сервер закроет его кроном в ближайшее время.
        final created = DateTime.tryParse(
          record.getStringValue('created').replaceFirst(' ', 'T'),
        );
        if (created != null &&
            now.difference(created.toUtc()) > const Duration(seconds: 60)) {
          continue;
        }
        _applyRinging(CallInfo.fromRecord(record));
      }
    } catch (_) {
      // Офлайн — некритично.
    }
  }

  void _applyRinging(CallInfo call) {
    final myId = _pb.authStore.record?.id ?? '';
    if (call.caller == myId) {
      state = CallState(outgoing: call);
    } else if (call.callee == myId) {
      state = CallState(incoming: call);
    }
    _armRingTimer(call);
  }

  /// Если ringing тянется (callee не отвечает, сервер недоступен) — закрываем
  /// вызов через 60 секунд от создания. Сервер делает то же кроном; это
  /// страховка, если событие ended не придёт.
  void _armRingTimer(CallInfo call) {
    _ringTimer?.cancel();
    const ttl = Duration(seconds: 60);
    var remaining = ttl;
    final created = call.createdAt;
    if (created != null) {
      remaining = ttl - DateTime.now().toUtc().difference(created);
    }
    if (remaining <= Duration.zero) {
      remaining = const Duration(seconds: 1);
    }
    _ringTimer = Timer(remaining, () {
      _ringTimer = null;
      final active = state.outgoing ?? state.incoming;
      if (active != null && active.id == call.id) {
        debugPrint('calls: ringing timeout 60s — закрываю ${call.id}');
        unawaited(endCall());
      }
    });
  }

  /// Вызов из пуша (тап по уведомлению): подтягиваем запись `calls` и
  /// показываем входящий/подключаемся, если вызов ещё актуален.
  /// true — вызов актуален (ringing/accepted) и состояние обновлено.
  Future<bool> openFromNotification({
    required String chatId,
    required String callId,
  }) async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return false;
    CallInfo? call;
    try {
      if (callId.isNotEmpty) {
        call = CallInfo.fromRecord(
          await _pb.collection('calls').getOne(callId),
        );
      } else if (chatId.isNotEmpty) {
        final list = await _pb
            .collection('calls')
            .getList(
              page: 1,
              perPage: 1,
              filter: 'chat="$chatId" && (caller="$myId" || callee="$myId")',
              sort: '-created',
            );
        if (list.items.isNotEmpty) {
          call = CallInfo.fromRecord(list.items.first);
        }
      }
    } catch (_) {
      return false;
    }
    if (call == null) return false;
    if (call.caller != myId && call.callee != myId) return false;
    if (call.status == 'ringing') {
      final created = call.createdAt;
      if (created != null &&
          DateTime.now().toUtc().difference(created) >
              const Duration(seconds: 60)) {
        return false;
      }
      _applyRinging(call);
      return true;
    }
    if (call.status == 'accepted') {
      if (_session == null && !_connecting) _onUpdate(call);
      return true;
    }
    return false;
  }

  void _onEvent(RecordSubscriptionEvent e) {
    final record = e.record;
    if (record == null) return;
    final call = CallInfo.fromRecord(record);
    final myId = _pb.authStore.record?.id ?? '';
    if (call.caller != myId && call.callee != myId) return;

    switch (e.action) {
      case 'create':
        debugPrint('calls: create event ${call.id} status=${call.status}');
        _applyRinging(call);
      case 'update':
        _onUpdate(call);
      case 'delete':
        _endSession();
        state = const CallState();
    }
  }

  void _onUpdate(CallInfo call) {
    debugPrint('calls: update status=${call.status} call=${call.id}');
    if (call.status != 'ringing') _ringTimer?.cancel();
    switch (call.status) {
      case 'accepted':
        // Событие приходит обеим сторонам; подключаемся идемпотентно.
        if (_session != null || _connecting) return;
        state = CallState(pending: call, connecting: true);
        unawaited(_connect(call));
      case 'declined':
        _endSession();
        state = CallState(pending: call, error: 'Вызов отклонён');
      case 'ended':
        _endSession();
        state = const CallState();
      default:
        if (call.status == 'ringing') _applyRinging(call);
    }
  }

  /// Переопределение камеры при ответе на входящий вызов (null — по настройке).
  bool? _acceptCameraOverride;

  Future<void> _connect(CallInfo call) async {
    _connecting = true;
    _mediaWarning = null;
    debugPrint('calls: _connect start chat=${call.chatId}');
    try {
      // Дожидаемся полного освобождения предыдущей комнаты (иначе на Windows
      // микрофон может остаться занятым и следующий звонок останется без звука).
      final prev = _teardown;
      if (prev != null) {
        await prev.timeout(const Duration(seconds: 6));
        _teardown = null;
      }

      final settings = ref.read(mediaSettingsProvider);
      debugPrint(
        'calls: устройства mic=${settings.micDeviceId} cam=${settings.cameraDeviceId} '
        'speaker=${settings.speakerDeviceId}',
      );

      // Разрешения и токен независимы → запрашиваем параллельно, чтобы
      // звонок соединялся быстрее. Runtime-разрешения осмысленны только на
      // мобильных/macOS: у plugin нет реализации для Linux/Windows, и
      // request() бросает MissingPluginException — тогда пропускаем гейт и
      // публикуем медиа best-effort (нет устройств → звонок всё равно
      // conectится, просто без соответствующего трека).
      final permFuture = _checkMediaPermissions();
      final tokenFuture = _fetchToken(call.chatId);
      final permOk = await permFuture;
      final data = await tokenFuture;
      debugPrint('calls: токен получен serverUrl=${data.serverUrl}');
      if (!permOk) {
        _connecting = false;
        state = CallState(
          pending: call,
          error: 'Нет доступа к камере или микрофону',
        );
        return;
      }
      // Явно выбираем устройства в WebRTC ADM: RoomOptions.speakerDeviceId
      // на десктопе игнорируется (см. audio_devices.dart).
      await applyAudioDevices(
        micDeviceId: settings.micDeviceId,
        speakerDeviceId: settings.speakerDeviceId,
      );
      final room = Room(
        roomOptions: RoomOptions(
          defaultAudioCaptureOptions: AudioCaptureOptions(
            deviceId: settings.micDeviceId,
          ),
          defaultCameraCaptureOptions: cameraOptionsFor(settings),
          defaultAudioOutputOptions: AudioOutputOptions(
            deviceId: settings.speakerDeviceId,
          ),
        ),
      );
      try {
        await room
            .connect(data.serverUrl, data.token)
            .timeout(const Duration(seconds: 20));
      } catch (e) {
        room.dispose();
        rethrow;
      }
      debugPrint('calls: room.connect OK');
      // Повторно применяем после инициализации аудио-движка (до публикации
      // микрофона), чтобы выбранные наушники/микрофон точно задействовались.
      await applyAudioDevices(
        micDeviceId: settings.micDeviceId,
        speakerDeviceId: settings.speakerDeviceId,
      );
      final local = room.localParticipant;
      // Настройки «начать с выключенными» — трек не публикуется вовсе.
      // [_acceptCameraOverride] (кнопка «Ответить с камерой») перекрывает
      // настройку startWithCameraOff при ответе на входящий вызов.
      if (!settings.startWithMicOff) {
        await _publishSafe(local, camera: false);
      }
      final cameraOn = _acceptCameraOverride ?? !settings.startWithCameraOff;
      _acceptCameraOverride = null;
      if (cameraOn) {
        await _publishSafe(local, camera: true);
      }
      try {
        // Громкая связь по умолчанию (иначе — Earpiece).
        await AudioManager.instance.setSpeakerOutputPreferred(true);
      } catch (_) {
        // Аудио-роутинг не критичен для соединения.
      }

      _session = CallSession(room, call);
      _connecting = false;
      state = CallState(session: _session, warning: _mediaWarning);
      debugPrint('calls: сессия установлена');
      // Android: foreground-сервис — звонок не обрывается при сворачивании.
      unawaited(_ensureAndroidBackground());
    } catch (e, s) {
      _connecting = false;
      debugPrint('calls: ОШИБКА подключения: $e');
      debugPrintStack(stackTrace: s, label: 'calls connect');
      state = CallState(
        pending: call,
        error: 'Не удалось подключиться к звонку',
      );
    }
  }

  /// Запрашивает разрешения камеры/микрофона. false — если доступ не дан;
  /// если plugin недоступен (десктоп) — гейт пропускается (true).
  Future<bool> _checkMediaPermissions() async {
    try {
      final statuses = await [
        Permission.camera,
        Permission.microphone,
      ].request();
      final camOk = statuses[Permission.camera]?.isGranted ?? false;
      final micOk = statuses[Permission.microphone]?.isGranted ?? false;
      if (!camOk || !micOk) {
        debugPrint('calls: нет доступа cam=$camOk mic=$micOk');
        return false;
      }
      return true;
    } catch (_) {
      debugPrint('calls: гейт разрешений пропущен (нет плагина на десктопе)');
      return true;
    }
  }

  /// Публикует микрофон/камеру, не роняя весь звонок: если устройства нет
  /// (или платформа его не поддерживает), просто логируем и продолжаем —
  /// соединение с комнатой остаётся. Для микрофона дополнительно проверяем,
  /// что публикация реально состоялась (на Windows после первого звонка трек
  /// мог «залипнуть» — тогда пересоздаём его одним выключением/включением).
  Future<void> _publishSafe(
    LocalParticipant? local, {
    required bool camera,
  }) async {
    if (local == null) return;
    final label = camera ? 'камеры' : 'микрофона';
    try {
      if (camera) {
        // Явные параметры качества/устройства — не полагаемся на дефолты RoomOptions.
        final settings = ref.read(mediaSettingsProvider);
        await local
            .setCameraEnabled(true, cameraCaptureOptions: cameraOptionsFor(settings))
            .timeout(const Duration(seconds: 5));
        if (!local.isCameraEnabled()) {
          debugPrint('calls: камера не опубликована после setCameraEnabled');
        }
      } else {
        var publication =
            await local.setMicrophoneEnabled(true).timeout(const Duration(seconds: 5));
        // Громкая связь включена по умолчанию → без аппаратного эхоподавления
        // звук из динамика просачивается в микрофон (эхо).
        await applyEchoCancellation(publication?.track);
        if (!_micPublished(local, publication)) {
          debugPrint('calls: микрофон не опубликован — пересоздаю трек');
          try {
            await local.setMicrophoneEnabled(false).timeout(const Duration(seconds: 3));
            publication =
                await local.setMicrophoneEnabled(true).timeout(const Duration(seconds: 5));
            await applyEchoCancellation(publication?.track);
          } catch (e) {
            debugPrint('calls: повторная публикация микрофона не удалась: $e');
          }
        }
        if (!_micPublished(local, publication)) {
          debugPrint(
            'calls: ВНИМАНИЕ — микрофон так и не опубликован '
            '(собеседник не слышит), isMicrophoneEnabled=${local.isMicrophoneEnabled()}',
          );
          _setWarning('Микрофон не работает — проверьте настройки звука');
        }
      }
      debugPrint('calls: $label опубликован(а)');
    } catch (e) {
      debugPrint('calls: публикация $label не удалась (нет устройства?): $e');
      if (!camera) {
        _setWarning('Микрофон не работает — проверьте настройки звука');
      }
    }
  }

  bool _micPublished(LocalParticipant local, LocalTrackPublication? publication) {
    return local.isMicrophoneEnabled() &&
        publication != null &&
        !publication.muted;
  }

  /// Предупреждение поверх установленного соединения (звонок не рвём).
  void _setWarning(String message) {
    _mediaWarning = message;
    final current = state;
    state = CallState(
      incoming: current.incoming,
      outgoing: current.outgoing,
      pending: current.pending,
      session: current.session,
      connecting: current.connecting,
      error: current.error,
      warning: message,
    );
  }

  /// Публичный способ показать медиа-предупреждение (например, из экрана звонка).
  void showMediaWarning(String message) => _setWarning(message);

  /// Применить новое качество видео к активному звонку: если камера
  /// опубликована — пересоздать трек с новыми параметрами (restartTrack),
  /// иначе ничего не нужно (следующая публикация возьмёт настройки).
  Future<void> applyVideoQuality() async {
    final session = _session;
    if (session == null) return;
    final local = session.room.localParticipant;
    if (local == null) return;
    final publication = local.getTrackPublicationBySource(TrackSource.camera);
    final track = publication?.track;
    if (track is! LocalVideoTrack) return;
    final settings = ref.read(mediaSettingsProvider);
    try {
      await track.restartTrack(cameraOptionsFor(settings));
      debugPrint('calls: качество видео применено к активному звонку');
    } catch (e) {
      debugPrint('calls: restartTrack для качества не удался: $e');
    }
  }

  /// Запрос LiveKit-токена у сервиса на VPS (Bearer — сессия PocketBase).
  Future<({String token, String serverUrl})> _fetchToken(String chatId) async {
    final auth = _pb.authStore.token;
    final client = HttpClient();
    try {
      final request = await client
          .postUrl(Uri.parse(kLkTokenUrl))
          .timeout(const Duration(seconds: 10));
      request.headers.contentType = ContentType.json;
      request.headers.set('Authorization', 'Bearer $auth');
      // Явный contentLength: без него Dart шлёт chunked-тело,
      // а токен-сервис его не парсит (502 от Traefik).
      final payload = utf8.encode(jsonEncode({'chat': chatId}));
      request.contentLength = payload.length;
      request.add(payload);
      final response = await request
          .close()
          .timeout(const Duration(seconds: 10));
      final body = await response
          .transform(utf8.decoder)
          .join()
          .timeout(const Duration(seconds: 10));
      if (response.statusCode != 200) {
        throw Exception('Токен-сервис: HTTP ${response.statusCode}');
      }
      final json = jsonDecode(body) as Map<String, dynamic>;
      return (
        token: json['token'] as String,
        serverUrl: json['serverUrl'] as String,
      );
    } finally {
      client.close();
    }
  }

  /// Начать звонок в чат: создать запись `calls` (статус ringing).
  Future<void> startCall(String chatId, String calleeId) async {
    final myId = _pb.authStore.record?.id ?? '';
    debugPrint('calls: startCall chat=$chatId callee=$calleeId my=$myId');
    try {
      final record = await _pb
          .collection('calls')
          .create(
            body: {
              'chat': chatId,
              'caller': myId,
              'callee': calleeId,
              'status': 'ringing',
            },
          );
      debugPrint(
        'calls: запись создана ${record.id} status=${record.getStringValue('status')}',
      );
      state = CallState(outgoing: CallInfo.fromRecord(record));
    } catch (e, s) {
      debugPrint('calls: startCall ОШИБКА: $e');
      debugPrintStack(stackTrace: s, label: 'startCall');
      rethrow;
    }
  }

  /// Ответить на входящий вызов: accepted → событие подключит обе стороны.
  /// Статус обновляется сразу (оверлей исчезает, экран показывает «Подключение…»).
  ///
  /// [withCamera] — ответить с включённой камерой (кнопка «Ответить с
  /// камерой»): перекрывает настройку `startWithCameraOff`. null — по
  /// настройке пользователя.
  Future<void> accept(CallInfo call, {bool? withCamera}) async {
    _ringTimer?.cancel();
    if (withCamera != null) _acceptCameraOverride = withCamera;
    state = CallState(pending: call, connecting: true);
    try {
      await _pb
          .collection('calls')
          .update(
            call.id,
            body: {
              'status': 'accepted',
              'accepted_at': formatPbDate(DateTime.now()),
            },
          );
    } catch (_) {
      // Сервер недоступен — событие не придёт, но попытка подключения
      // будет повторена при следующем update-событии.
    }
  }

  /// Отклонить входящий вызов.
  Future<void> decline(CallInfo call) async {
    _ringTimer?.cancel();
    state = const CallState();
    try {
      await _pb
          .collection('calls')
          .update(call.id, body: {'status': 'declined'});
    } catch (_) {
      // Сервер недоступен — локально вызов уже закрыт.
    }
  }

  /// Завершить вызов (обе стороны получают событие ended).
  /// Состояние сбрасывается сразу — повторный вызов идемпотентен.
  Future<void> endCall() async {
    final call =
        state.session?.call ??
        state.outgoing ??
        state.incoming ??
        state.pending;
    _ringTimer?.cancel();
    _endSession();
    state = const CallState();
    if (call != null) {
      try {
        await _pb
            .collection('calls')
            .update(call.id, body: {'status': 'ended'});
      } catch (_) {
        // Сервер недоступен — локально мы уже отключились.
      }
    }
  }

  void _endSession() {
    final session = _session;
    if (session == null) return;
    _session = null;
    _teardown = _teardownRoom(session);
    unawaited(_stopAndroidBackground());
  }

  /// Android: foreground-сервис, чтобы звонок не обрывался при свёрнутом
  /// приложении (тот же плагин flutter_background, что и в голосовых каналах).
  Future<void> _ensureAndroidBackground() async {
    if (kIsWeb || !Platform.isAndroid) return;
    try {
      final ok = await FlutterBackground.initialize(
        androidConfig: const FlutterBackgroundAndroidConfig(
          notificationTitle: 'Meshcall',
          notificationText: 'Идёт звонок',
          notificationImportance: AndroidNotificationImportance.normal,
          notificationIcon: AndroidResource(
            name: 'ic_launcher',
            defType: 'mipmap',
          ),
          enableWifiLock: true,
          showBadge: false,
          shouldRequestBatteryOptimizationsOff: false,
        ),
      );
      if (ok) {
        await FlutterBackground.enableBackgroundExecution();
      }
    } catch (e) {
      debugPrint('calls: android background error $e');
    }
  }

  Future<void> _stopAndroidBackground() async {
    if (kIsWeb || !Platform.isAndroid) return;
    try {
      if (FlutterBackground.isBackgroundExecutionEnabled) {
        await FlutterBackground.disableBackgroundExecution();
      }
    } catch (_) {}
  }

  /// Останавливает локальные треки и полностью освобождает комнату.
  /// Явный stop() треков — страховка: на Windows устройство микрофона
  /// может не освободиться сразу после disconnect, и следующий звонок
  /// останется без звука с микрофона.
  Future<void> _teardownRoom(CallSession session) async {
    try {
      final local = session.room.localParticipant;
      if (local != null) {
        final tracks = <LocalTrack?>[
          ...local.audioTrackPublications.map((p) => p.track),
          ...local.videoTrackPublications.map((p) => p.track),
        ].whereType<LocalTrack>().toList();
        for (final track in tracks) {
          try {
            await track.stop().timeout(const Duration(seconds: 3));
          } catch (_) {
            // Трек уже остановлен или платформа его не поддерживает.
          }
        }
      }
    } catch (_) {}
    try {
      await session.room.disconnect().timeout(const Duration(seconds: 5));
    } catch (_) {
      // Уже отключены.
    }
    try {
      session.room.dispose();
    } catch (_) {}
    debugPrint('calls: комната освобождена');
  }
}

/// Эхоподавление (AEC) микрофона.
///
/// На Android дефолтный режим SDK `automatic` часто не задействует
/// аппаратный эхоподавитель, поэтому при громкой связи микрофон ловит
/// звук из динамика (эхо). Принудительно включаем `platform` (аппаратный
/// AEC); если устройство его не поддерживает — откат на `automatic`.
/// Применяется после каждой публикации микрофона (в т.ч. при re-toggle).
Future<void> applyEchoCancellation(LocalTrack? track) async {
  if (track is! LocalAudioTrack) return;
  try {
    await track
        // ignore: experimental_member_use
        .setAudioProcessingOptions(const AudioProcessingOptions(
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          highPassFilter: false,
          // ignore: experimental_member_use
          echoCancellationMode: AudioProcessingMode.platform,
        ))
        .timeout(const Duration(seconds: 3));
    debugPrint('calls: AEC включён (аппаратный, platform)');
    // ignore: experimental_member_use
  } on AudioProcessingException catch (e) {
    debugPrint('calls: AEC hardware недоступен ($e) → фоллбэк automatic');
    try {
      await track
          // ignore: experimental_member_use
          .setAudioProcessingOptions(const AudioProcessingOptions(
            echoCancellation: true,
            noiseSuppression: true,
            autoGainControl: true,
            highPassFilter: false,
          ))
          .timeout(const Duration(seconds: 3));
    } catch (_) {
      // Обработка остаётся дефолтной — звонок всё равно работает.
    }
  } catch (e) {
    debugPrint('calls: AEC не применён (не критично): $e');
  }
}
