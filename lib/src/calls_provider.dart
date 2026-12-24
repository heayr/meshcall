import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:livekit_client/livekit_client.dart';
import 'package:pocketbase/pocketbase.dart';
import 'package:permission_handler/permission_handler.dart';

import 'auth_controller.dart';
import 'models.dart';

/// URL сервиса выдачи LiveKit-токенов (роут Traefik `/lk` на VPS).
const String kLkTokenUrl = 'https://ms.nologs.website/lk/token';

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

  Future<void> _connect(CallInfo call) async {
    _connecting = true;
    debugPrint('calls: _connect start chat=${call.chatId}');
    try {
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
      final room = Room();
      try {
        await room
            .connect(data.serverUrl, data.token)
            .timeout(const Duration(seconds: 20));
      } catch (e) {
        room.dispose();
        rethrow;
      }
      debugPrint('calls: room.connect OK');
      final local = room.localParticipant;
      await _publishSafe(local, camera: false);
      await _publishSafe(local, camera: true);
      try {
        // Громкая связь по умолчанию (иначе — Earpiece).
        await AudioManager.instance.setSpeakerOutputPreferred(true);
      } catch (_) {
        // Аудио-роутинг не критичен для соединения.
      }

      _session = CallSession(room, call);
      _connecting = false;
      state = CallState(session: _session);
      debugPrint('calls: сессия установлена');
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
  /// соединение с комнатой остаётся.
  Future<void> _publishSafe(
    LocalParticipant? local, {
    required bool camera,
  }) async {
    if (local == null) return;
    final label = camera ? 'камеры' : 'микрофона';
    try {
      if (camera) {
        await local.setCameraEnabled(true).timeout(const Duration(seconds: 5));
      } else {
        final publication =
            await local.setMicrophoneEnabled(true).timeout(const Duration(seconds: 5));
        // Громкая связь включена по умолчанию → без аппаратного эхоподавления
        // звук из динамика просачивается в микрофон (эхо).
        await applyEchoCancellation(publication?.track);
      }
      debugPrint('calls: $label опубликован(а)');
    } catch (e) {
      debugPrint('calls: публикация $label не удалась (нет устройства?): $e');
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
  Future<void> accept(CallInfo call) async {
    _ringTimer?.cancel();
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
    unawaited(() async {
      try {
        await session.room.disconnect();
      } catch (_) {
        // Уже отключены.
      }
      session.room.dispose();
    }());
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
