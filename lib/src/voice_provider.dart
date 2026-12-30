import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_background/flutter_background.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart' as rtc;
import 'package:livekit_client/livekit_client.dart';
import 'package:permission_handler/permission_handler.dart';
import 'package:pocketbase/pocketbase.dart';

import 'audio_devices.dart';
import 'auth_controller.dart';
import 'calls_provider.dart';
import 'media_settings.dart';
import 'pb.dart';

/// Голосовой канал группы (коллекция `voice_channels`).
class VoiceChannel {
  const VoiceChannel({
    required this.id,
    required this.chatId,
    required this.name,
    required this.createdBy,
    this.createdAt,
  });

  final String id;
  final String chatId;
  final String name;
  final String createdBy;
  final DateTime? createdAt;

  factory VoiceChannel.fromRecord(RecordModel record) {
    final raw = record.getStringValue('created');
    return VoiceChannel(
      id: record.id,
      chatId: record.getStringValue('chat'),
      name: record.getStringValue('name'),
      createdBy: record.getStringValue('created_by'),
      createdAt: raw.isEmpty
          ? null
          : DateTime.tryParse(raw.replaceFirst(' ', 'T'))?.toUtc(),
    );
  }
}

/// Присутствие участника в голосовом канале (`voice_participants`).
///
/// Записи создаёт/удаляет только token-сервер по webhook-событиям LiveKit;
/// клиенты читают их и подписаны на realtime.
class VoiceParticipant {
  const VoiceParticipant({
    required this.id,
    required this.channelId,
    required this.chatId,
    required this.userId,
  });

  final String id;
  final String channelId;
  final String chatId;
  final String userId;

  factory VoiceParticipant.fromRecord(RecordModel record) => VoiceParticipant(
    id: record.id,
    channelId: record.getStringValue('channel'),
    chatId: record.getStringValue('chat'),
    userId: record.getStringValue('user'),
  );
}

/// Все видимые голосовые каналы (только чаты, где я состою — ListRule PB).
final voiceChannelsProvider =
    AsyncNotifierProvider<VoiceChannelsNotifier, List<VoiceChannel>>(
      VoiceChannelsNotifier.new,
    );

class VoiceChannelsNotifier extends AsyncNotifier<List<VoiceChannel>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);
  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<VoiceChannel>> build() async {
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <VoiceChannel>[];
    }
    final records = await _pb
        .collection('voice_channels')
        .getFullList(sort: 'created');
    final list = [for (final r in records) VoiceChannel.fromRecord(r)];
    unawaited(_subscribe());
    return list;
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe?.call();
      _unsubscribe = await _pb
          .collection('voice_channels')
          .subscribe('*', _onEvent);
      ref.onDispose(() => _unsubscribe?.call());
    } catch (_) {
      // Realtime недоступен — список обновится при следующем входе.
    }
  }

  void _onEvent(RecordSubscriptionEvent e) {
    final record = e.record;
    if (record == null) return;
    final current = state.value;
    if (current == null) return;
    final next = [...current];
    final incoming = VoiceChannel.fromRecord(record);
    switch (e.action) {
      case 'delete':
        next.removeWhere((c) => c.id == incoming.id);
      case 'create':
      case 'update':
        final i = next.indexWhere((c) => c.id == incoming.id);
        if (i < 0) {
          next.add(incoming);
        } else {
          next[i] = incoming;
        }
    }
    state = AsyncData(next);
  }

  Future<VoiceChannel> create(String chatId, String name) async {
    final myId = _pb.authStore.record?.id ?? '';
    final record = await _pb
        .collection('voice_channels')
        .create(
          body: {
            'chat': chatId,
            'name': name.trim(),
            'created_by': myId,
          },
        );
    final channel = VoiceChannel.fromRecord(record);
    final current = state.value ?? const <VoiceChannel>[];
    if (!current.any((c) => c.id == channel.id)) {
      state = AsyncData([...current, channel]);
    }
    return channel;
  }

  Future<bool> rename(String channelId, String name) async {
    try {
      final record = await _pb
          .collection('voice_channels')
          .update(channelId, body: {'name': name.trim()});
      final incoming = VoiceChannel.fromRecord(record);
      final current = state.value;
      if (current != null) {
        final next = [...current];
        final i = next.indexWhere((c) => c.id == channelId);
        if (i >= 0) {
          next[i] = incoming;
        } else {
          next.add(incoming);
        }
        state = AsyncData(next);
      }
      // Если я в этом канале — обновляем название в мини-панели/экране.
      ref.read(voiceRoomProvider.notifier).updateChannelName(channelId, name.trim());
      return true;
    } catch (e) {
      debugPrint('voice: rename failed $e');
      return false;
    }
  }

  Future<bool> delete(String channelId) async {
    try {
      // Сначала закрываем активную комнату (если она есть), чтобы все
      // участники отключились, затем удаляем сам канал.
      await _postVoiceEnd(_pb.authStore.token, channelId);
      await _pb.collection('voice_channels').delete(channelId);
      final current = state.value;
      if (current != null) {
        state = AsyncData(current.where((c) => c.id != channelId).toList());
      }
      if (ref.read(voiceRoomProvider).channelId == channelId) {
        await ref.read(voiceRoomProvider.notifier).leave();
      }
      return true;
    } catch (e) {
      debugPrint('voice: delete failed $e');
      return false;
    }
  }
}

/// Каналы конкретного чата.
final voiceChannelsForChatProvider =
    Provider.family<List<VoiceChannel>, String>((ref, chatId) {
      final list = ref.watch(voiceChannelsProvider).value ?? const <VoiceChannel>[];
      return [for (final c in list) if (c.chatId == chatId) c];
    });

/// Все записи присутствия, видимые текущему пользователю.
final voiceParticipantsProvider =
    AsyncNotifierProvider<VoiceParticipantsNotifier, List<VoiceParticipant>>(
      VoiceParticipantsNotifier.new,
    );

class VoiceParticipantsNotifier extends AsyncNotifier<List<VoiceParticipant>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);
  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<VoiceParticipant>> build() async {
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <VoiceParticipant>[];
    }
    final records = await _pb
        .collection('voice_participants')
        .getFullList(sort: 'created');
    final list = [for (final r in records) VoiceParticipant.fromRecord(r)];
    unawaited(_subscribe());
    return list;
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe?.call();
      _unsubscribe = await _pb
          .collection('voice_participants')
          .subscribe('*', _onEvent);
      ref.onDispose(() => _unsubscribe?.call());
    } catch (_) {
      // Realtime недоступен — присутствие обновится при перезаходе.
    }
  }

  void _onEvent(RecordSubscriptionEvent e) {
    final record = e.record;
    if (record == null) return;
    final current = state.value;
    if (current == null) return;
    final next = [...current];
    final incoming = VoiceParticipant.fromRecord(record);
    switch (e.action) {
      case 'delete':
        next.removeWhere((p) => p.id == incoming.id);
      case 'create':
      case 'update':
        final i = next.indexWhere((p) => p.id == incoming.id);
        if (i < 0) {
          next.add(incoming);
        } else {
          next[i] = incoming;
        }
    }
    state = AsyncData(next);
  }
}

/// Участники конкретного голосового канала (для счётчика под каналом).
final voiceParticipantsForChannelProvider =
    Provider.family<List<VoiceParticipant>, String>((ref, channelId) {
      final list =
          ref.watch(voiceParticipantsProvider).value ?? const <VoiceParticipant>[];
      return [for (final p in list) if (p.channelId == channelId) p];
    });

/// Сколько человек сейчас в голосовых каналах конкретного чата
/// (зелёный индикатор у группы в списке чатов).
final voiceActiveInChatProvider = Provider.family<int, String>((ref, chatId) {
  final list =
      ref.watch(voiceParticipantsProvider).value ?? const <VoiceParticipant>[];
  var count = 0;
  for (final p in list) {
    if (p.chatId == chatId) count++;
  }
  return count;
});

/// Активный голосовой канал чата [chatId] (для подсветки на карточке группы).
final voiceActiveChannelIdsForChatProvider =
    Provider.family<Set<String>, String>((ref, chatId) {
      final list =
          ref.watch(voiceParticipantsProvider).value ?? const <VoiceParticipant>[];
      return {
        for (final p in list)
          if (p.chatId == chatId) p.channelId,
      };
    });

/// Состояние голосовой комнаты (единая на всё приложение — комната живёт,
/// пока пользователь не выйдет явно, даже если свернуть экран в мини-панель).
class VoiceRoomState {
  const VoiceRoomState({
    this.channelId = '',
    this.chatId = '',
    this.channelName = '',
    this.room,
    this.connecting = false,
    this.error,
    this.warning,
    this.startedAt,
    this.ended = false,
  });

  final String channelId;
  final String chatId;
  final String channelName;
  final Room? room;
  final bool connecting;
  final String? error;
  final String? warning;
  final DateTime? startedAt;

  /// Комната была закрыта сервером/владельцем (не моим «Выйти»).
  final bool ended;

  bool get active =>
      channelId.isNotEmpty && !ended && (room != null || connecting);
  bool get connected => room != null;

  VoiceRoomState copyWith({
    String? channelName,
    String? warning,
    bool clearWarning = false,
  }) {
    return VoiceRoomState(
      channelId: channelId,
      chatId: chatId,
      channelName: channelName ?? this.channelName,
      room: room,
      connecting: connecting,
      error: error,
      warning: clearWarning ? null : (warning ?? this.warning),
      startedAt: startedAt,
      ended: ended,
    );
  }
}

final voiceRoomProvider = NotifierProvider<VoiceRoomNotifier, VoiceRoomState>(
  VoiceRoomNotifier.new,
);

/// URL завершения комнаты для всех (владелец группы / основатель / can_invite).
const String kLkVoiceEndUrl = 'https://ms.nologs.website/lk/voice-end';

class VoiceRoomNotifier extends Notifier<VoiceRoomState> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  Room? _room;
  CancelListenFunc? _cancelDisconnect;
  Future<void>? _teardown;
  int _joinSeq = 0;

  @override
  VoiceRoomState build() {
    final status = ref.watch(authControllerProvider.select((s) => s.status));
    if (status != AuthStatus.active) {
      _joinSeq++;
      final room = _room;
      _room = null;
      _cancelDisconnect?.call();
      _cancelDisconnect = null;
      if (room != null) {
        final fut = _disposeRoom(room);
        _teardown = fut;
      }
      unawaited(_stopAndroidBackground());
      return const VoiceRoomState();
    }
    return const VoiceRoomState();
  }

  void updateChannelName(String channelId, String name) {
    if (state.channelId == channelId && name.isNotEmpty) {
      state = state.copyWith(channelName: name);
    }
  }

  /// Войти в канал (или переключиться с другого). Перед входом завершает
  /// активный 1-на-1 звонок — два аудиопотока одновременно не нужны.
  Future<void> join(VoiceChannel channel) async {
    final current = state;
    if (current.channelId == channel.id &&
        (current.connected || current.connecting)) {
      return;
    }
    if (current.active || current.connecting) {
      await _leaveInternal();
    }
    final seq = ++_joinSeq;

    // Дожидаемся освобождения предыдущей комнаты (Windows-микрофон).
    final prev = _teardown;
    if (prev != null) {
      try {
        await prev.timeout(const Duration(seconds: 6));
      } catch (_) {}
      _teardown = null;
    }
    // Голосовая комната и звонок 1:1 несовместимы — звонок завершаем.
    try {
      await ref.read(callsProvider.notifier).endCall();
    } catch (_) {}

    state = VoiceRoomState(
      channelId: channel.id,
      chatId: channel.chatId,
      channelName: channel.name,
      connecting: true,
    );

    try {
      final tokenData = await _fetchToken(channel.id);
      final settings = ref.read(mediaSettingsProvider);
      final micAllowed = await _requestMicPermission();
      // Явно выбираем устройства в WebRTC ADM: RoomOptions.speakerDeviceId
      // на десктопе игнорируется (см. audio_devices.dart).
      await applyAudioDevices(
        micDeviceId: settings.micDeviceId,
        speakerDeviceId: settings.speakerDeviceId,
      );
      final room = Room(
        roomOptions: RoomOptions(
          adaptiveStream: true,
          dynacast: true,
          defaultAudioCaptureOptions: AudioCaptureOptions(
            deviceId: settings.micDeviceId,
          ),
          defaultCameraCaptureOptions: CameraCaptureOptions(
            deviceId: settings.cameraDeviceId,
          ),
          defaultAudioOutputOptions: AudioOutputOptions(
            deviceId: settings.speakerDeviceId,
          ),
        ),
      );
      try {
        await room
            .connect(tokenData.serverUrl, tokenData.token)
            .timeout(const Duration(seconds: 20));
      } catch (_) {
        room.dispose();
        rethrow;
      }
      if (seq != _joinSeq) {
        // Пока подключались, пользователь вышел/переключился.
        unawaited(_disposeRoom(room));
        return;
      }
      // Повторно применяем после инициализации аудио-движка (до публикации
      // микрофона), чтобы выбранные наушники/микрофон точно задействовались.
      await applyAudioDevices(
        micDeviceId: settings.micDeviceId,
        speakerDeviceId: settings.speakerDeviceId,
      );
      final local = room.localParticipant;
      String? warning;
      if (micAllowed) {
        // Voice-first: камера по умолчанию выключена, микрофон — включён.
        if (!settings.startWithMicOff && local != null) {
          final ok = await _publishMic(local);
          if (!ok) {
            warning = 'Микрофон не работает — проверьте настройки звука';
          }
        }
      } else {
        warning = 'Нет доступа к микрофону';
      }
      try {
        await AudioManager.instance.setSpeakerOutputPreferred(true);
      } catch (_) {
        // Аудио-роутинг не критичен.
      }
      if (seq != _joinSeq) {
        unawaited(_disposeRoom(room));
        return;
      }
      _room = room;
      _cancelDisconnect = room.events.on<RoomDisconnectedEvent>((_) {
        if (identical(_room, room)) _onRoomDisconnected(room);
      });
      state = VoiceRoomState(
        channelId: channel.id,
        chatId: channel.chatId,
        channelName: channel.name,
        room: room,
        warning: warning,
        startedAt: DateTime.now(),
      );
      debugPrint('voice: joined ${channel.id}');
    } catch (e, s) {
      debugPrint('voice: join error $e');
      debugPrintStack(stackTrace: s, label: 'voice join');
      if (seq == _joinSeq) {
        state = VoiceRoomState(
          channelId: channel.id,
          chatId: channel.chatId,
          channelName: channel.name,
          error: 'Не удалось подключиться к голосовому каналу',
        );
      }
    }
  }

  void _onRoomDisconnected(Room room) {
    if (!identical(_room, room)) return;
    _room = null;
    _cancelDisconnect?.call();
    _cancelDisconnect = null;
    final prev = state;
    if (prev.channelId == (room.name ?? '').replaceFirst('voice-', '')) {
      state = VoiceRoomState(
        channelId: prev.channelId,
        chatId: prev.chatId,
        channelName: prev.channelName,
        ended: true,
      );
    } else {
      state = const VoiceRoomState();
    }
    _teardown = _disposeRoom(room);
    unawaited(_stopAndroidBackground());
  }

  Future<void> leave() => _leaveInternal();

  Future<void> _leaveInternal() async {
    _joinSeq++;
    final room = _room;
    _room = null;
    _cancelDisconnect?.call();
    _cancelDisconnect = null;
    if (state.channelId.isNotEmpty ||
        state.connecting ||
        state.error != null ||
        state.ended) {
      state = const VoiceRoomState();
    }
    if (room != null) {
      final fut = _disposeRoom(room);
      _teardown = fut;
      await fut;
    }
    await _stopAndroidBackground();
  }

  /// Останавливает локальные треки и полностью освобождает комнату.
  Future<void> _disposeRoom(Room room) async {
    try {
      final local = room.localParticipant;
      if (local != null) {
        final tracks = <LocalTrack?>[
          ...local.audioTrackPublications.map((p) => p.track),
          ...local.videoTrackPublications.map((p) => p.track),
        ].whereType<LocalTrack>().toList();
        for (final track in tracks) {
          try {
            await track.stop().timeout(const Duration(seconds: 3));
          } catch (_) {}
        }
      }
    } catch (_) {}
    try {
      await room.disconnect().timeout(const Duration(seconds: 5));
    } catch (_) {}
    try {
      room.dispose();
    } catch (_) {}
    debugPrint('voice: room disposed');
  }

  Future<bool> _requestMicPermission() async {
    try {
      final status = await Permission.microphone.request();
      return status.isGranted;
    } catch (_) {
      // Десктоп: permission_handler не реализован — пускаем без гейта.
      return true;
    }
  }

  bool _micPublished(LocalParticipant local, LocalTrackPublication? pub) {
    return local.isMicrophoneEnabled() && pub != null && !pub.muted;
  }

  Future<bool> _publishMic(LocalParticipant local) async {
    try {
      var pub = await local
          .setMicrophoneEnabled(true)
          .timeout(const Duration(seconds: 5));
      await applyEchoCancellation(pub?.track);
      if (!_micPublished(local, pub)) {
        debugPrint('voice: микрофон не опубликован — пересоздаю трек');
        try {
          await local
              .setMicrophoneEnabled(false)
              .timeout(const Duration(seconds: 3));
          pub = await local
              .setMicrophoneEnabled(true)
              .timeout(const Duration(seconds: 5));
          await applyEchoCancellation(pub?.track);
        } catch (e) {
          debugPrint('voice: повторная публикация микрофона не удалась: $e');
        }
      }
      if (!_micPublished(local, pub)) {
        debugPrint('voice: ВНИМАНИЕ — микрофон так и не опубликован');
        return false;
      }
      return true;
    } catch (e) {
      debugPrint('voice: публикация микрофона не удалась: $e');
      return false;
    }
  }

  Future<void> toggleMic() async {
    final local = _room?.localParticipant;
    if (local == null) return;
    final enable = !local.isMicrophoneEnabled();
    try {
      final pub = await local.setMicrophoneEnabled(enable);
      if (enable) {
        await applyEchoCancellation(pub?.track);
        if (!_micPublished(local, pub)) {
          state = state.copyWith(
            warning: 'Микрофон не работает — проверьте настройки звука',
          );
        }
      }
    } catch (e) {
      debugPrint('voice: toggleMic error $e');
      if (enable) {
        state = state.copyWith(
          warning: 'Микрофон не работает — проверьте настройки звука',
        );
      }
    }
  }

  Future<void> toggleCamera() async {
    final local = _room?.localParticipant;
    if (local == null) return;
    final enable = !local.isCameraEnabled();
    try {
      await local.setCameraEnabled(enable);
    } catch (e) {
      debugPrint('voice: toggleCamera error $e');
      if (enable) {
        state = state.copyWith(
          warning: 'Камера не работает — проверьте настройки камеры',
        );
      }
    }
  }

  bool get isScreenSharing =>
      _room?.localParticipant?.isScreenShareEnabled() ?? false;

  /// Включить демонстрацию экрана. На десктопе нужен [sourceId] из
  /// [ScreenSelectDialog]; на Android разрешение MediaProjection спрашивается
  /// внутри. Возвращает false при отказе/ошибке.
  Future<bool> startScreenShare({String? sourceId}) async {
    final local = _room?.localParticipant;
    if (local == null) return false;
    try {
      if (!kIsWeb && Platform.isAndroid) {
        // Согласие на захват экрана (системный диалог MediaProjection).
        // На Android 14+ сразу предлагаем захват всего экрана (без выбора
        // одного приложения), чтобы не было лишнего шага и провалов.
        final granted = await rtc.Helper.requestCapturePermission(
          fullScreenOnly: true,
        );
        if (!granted) return false;
        await _ensureAndroidBackground();
      }
      final options = ScreenShareCaptureOptions(
        sourceId: sourceId,
        maxFrameRate: 15.0,
        captureScreenAudio: false,
      );
      await local.setScreenShareEnabled(
        true,
        screenShareCaptureOptions: options,
      );
      return true;
    } catch (e, s) {
      debugPrint('voice: startScreenShare error $e');
      debugPrintStack(stackTrace: s, label: 'screen share');
      await _stopAndroidBackground();
      return false;
    }
  }

  Future<void> stopScreenShare() async {
    final local = _room?.localParticipant;
    if (local == null) return;
    try {
      await local.setScreenShareEnabled(false);
    } catch (e) {
      debugPrint('voice: stopScreenShare error $e');
    }
    await _stopAndroidBackground();
  }

  /// Android: foreground-сервис, чтобы захват экрана не прерывался в фоне.
  Future<void> _ensureAndroidBackground() async {
    if (kIsWeb || !Platform.isAndroid) return;
    try {
      final ok = await FlutterBackground.initialize(
        androidConfig: const FlutterBackgroundAndroidConfig(
          notificationTitle: 'Meshcall',
          notificationText: 'Демонстрация экрана',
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
      debugPrint('voice: android background error $e');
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

  /// Завершить голосовой канал для всех (владелец/основатель/can_invite):
  /// сервер удаляет LiveKit-комнату, все участники отключаются.
  Future<bool> endForAll() async {
    final channelId = state.channelId;
    if (channelId.isEmpty) return false;
    final ok = await _postVoiceEnd(_pb.authStore.token, channelId);
    if (ok) await _leaveInternal();
    return ok;
  }

  Future<({String token, String serverUrl})> _fetchToken(String channelId) async {
    final auth = _pb.authStore.token;
    final client = HttpClient();
    try {
      final request = await client
          .postUrl(Uri.parse(kLkTokenUrl))
          .timeout(const Duration(seconds: 10));
      request.headers.contentType = ContentType.json;
      request.headers.set('Authorization', 'Bearer $auth');
      final payload = utf8.encode(jsonEncode({'channel': channelId}));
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
}

/// POST /lk/voice-end — завершить комнату канала для всех (сервер проверяет
/// права: владелец группы / основатель / can_invite).
Future<bool> _postVoiceEnd(String auth, String channelId) async {
  final client = HttpClient();
  try {
    final request = await client
        .postUrl(Uri.parse(kLkVoiceEndUrl))
        .timeout(const Duration(seconds: 10));
    request.headers.contentType = ContentType.json;
    request.headers.set('Authorization', 'Bearer $auth');
    final payload = utf8.encode(jsonEncode({'channel': channelId}));
    request.contentLength = payload.length;
    request.add(payload);
    final response = await request
        .close()
        .timeout(const Duration(seconds: 10));
    await response.drain<void>().timeout(const Duration(seconds: 5));
    return response.statusCode == 200;
  } catch (e) {
    debugPrint('voice: voice-end error $e');
    return false;
  } finally {
    client.close();
  }
}

/// Профиль участника комнаты: имя и URL аватара из metadata токена.
({String name, String? avatarUrl}) voiceParticipantProfile(Participant p) {
  var name = p.name;
  var avatar = '';
  final raw = p.metadata;
  if (raw != null && raw.isNotEmpty) {
    try {
      final json = jsonDecode(raw);
      if (json is Map) {
        final n = (json['name'] ?? '').toString();
        if (n.isNotEmpty) name = n;
        avatar = (json['avatar'] ?? '').toString();
      }
    } catch (_) {}
  }
  if (name.isEmpty) name = p.identity;
  return (name: name, avatarUrl: avatarUrlFor(p.identity, avatar));
}

/// Видеотрек камеры участника (null — камера выключена/не опубликована).
VideoTrack? participantCameraTrack(Participant p) {
  final pub = p.getTrackPublicationBySource(TrackSource.camera);
  if (pub == null || pub.muted) return null;
  final track = pub.track;
  return track is VideoTrack ? track : null;
}

/// Активный экран (screen share) любого участника комнаты.
({VideoTrack track, Participant owner})? roomScreenShareTrack(Room room) {
  final local = room.localParticipant;
  final all = <Participant>[
    ?local,
    ...room.remoteParticipants.values,
  ];
  for (final p in all) {
    final pub = p.getTrackPublicationBySource(TrackSource.screenShareVideo);
    if (pub == null || pub.muted) continue;
    final track = pub.track;
    if (track is VideoTrack) {
      return (track: track, owner: p);
    }
  }
  return null;
}

/// Участники комнаты в порядке показа: я первый, остальные по времени входа.
List<Participant> roomParticipants(Room room) {
  final list = <Participant>[
    if (room.localParticipant != null) room.localParticipant!,
    ...room.remoteParticipants.values,
  ];
  final local = room.localParticipant;
  list.sort((a, b) {
    if (identical(a, local)) return -1;
    if (identical(b, local)) return 1;
    return a.joinedAt.compareTo(b.joinedAt);
  });
  return list;
}

