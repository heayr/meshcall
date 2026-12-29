import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Качество видео звонка (высота кадра). Значения — строки для хранения;
/// см. [videoParamsForQuality] в calls_provider.dart (маппинг в livekit-параметры).
const List<String> kVideoQualities = ['360p', '460p', '720p', '1080p'];

/// Настройки медиа для звонков (камера/звук), хранятся в SharedPreferences.
///
/// [micDeviceId]/[cameraDeviceId]/[speakerDeviceId] — deviceIds из
/// `Hardware.instance.audioInputs()/videoInputs()/audioOutputs()`; null —
/// устройство по умолчанию системы.
class MediaSettings {
  const MediaSettings({
    this.micDeviceId,
    this.cameraDeviceId,
    this.speakerDeviceId,
    this.startWithCameraOff = false,
    this.startWithMicOff = false,
    this.videoQuality = '720p',
  });

  final String? micDeviceId;
  final String? cameraDeviceId;
  final String? speakerDeviceId;

  /// Начинать звонок с выключенной камерой (собеседник увидит заглушку).
  final bool startWithCameraOff;

  /// Начинать звонок с выключенным микрофоном.
  final bool startWithMicOff;

  /// Качество исходящего видео: '360p' | '460p' | '720p' | '1080p'.
  /// Ниже качество — меньше трафика на слабой сети.
  final String videoQuality;

  MediaSettings copyWith({
    String? micDeviceId,
    String? cameraDeviceId,
    String? speakerDeviceId,
    bool clearMic = false,
    bool clearCamera = false,
    bool clearSpeaker = false,
    bool? startWithCameraOff,
    bool? startWithMicOff,
    String? videoQuality,
  }) {
    return MediaSettings(
      micDeviceId: clearMic ? null : (micDeviceId ?? this.micDeviceId),
      cameraDeviceId: clearCamera ? null : (cameraDeviceId ?? this.cameraDeviceId),
      speakerDeviceId: clearSpeaker ? null : (speakerDeviceId ?? this.speakerDeviceId),
      startWithCameraOff: startWithCameraOff ?? this.startWithCameraOff,
      startWithMicOff: startWithMicOff ?? this.startWithMicOff,
      videoQuality: videoQuality ?? this.videoQuality,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is MediaSettings &&
      other.micDeviceId == micDeviceId &&
      other.cameraDeviceId == cameraDeviceId &&
      other.speakerDeviceId == speakerDeviceId &&
      other.startWithCameraOff == startWithCameraOff &&
      other.startWithMicOff == startWithMicOff &&
      other.videoQuality == videoQuality;

  @override
  int get hashCode => Object.hash(
    micDeviceId,
    cameraDeviceId,
    speakerDeviceId,
    startWithCameraOff,
    startWithMicOff,
    videoQuality,
  );
}

final mediaSettingsProvider = NotifierProvider<MediaSettingsNotifier, MediaSettings>(
  MediaSettingsNotifier.new,
);

class MediaSettingsNotifier extends Notifier<MediaSettings> {
  static const _kMic = 'media_mic_device';
  static const _kCam = 'media_camera_device';
  static const _kSpeaker = 'media_speaker_device';
  static const _kStartCamOff = 'media_start_camera_off';
  static const _kStartMicOff = 'media_start_mic_off';
  static const _kVideoQuality = 'media_video_quality';

  @override
  MediaSettings build() {
    unawaited(_load());
    return const MediaSettings();
  }

  Future<void> _load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      state = MediaSettings(
        micDeviceId: _nullIfEmpty(prefs.getString(_kMic)),
        cameraDeviceId: _nullIfEmpty(prefs.getString(_kCam)),
        speakerDeviceId: _nullIfEmpty(prefs.getString(_kSpeaker)),
        startWithCameraOff: prefs.getBool(_kStartCamOff) ?? false,
        startWithMicOff: prefs.getBool(_kStartMicOff) ?? false,
        videoQuality: _qualityOrDefault(prefs.getString(_kVideoQuality)),
      );
    } catch (_) {
      // Без prefs — дефолты.
    }
  }

  static String? _nullIfEmpty(String? v) => (v == null || v.isEmpty) ? null : v;

  static String _qualityOrDefault(String? v) =>
      kVideoQualities.contains(v) ? v! : '720p';

  Future<void> setMicDevice(String? deviceId) async {
    state = state.copyWith(micDeviceId: deviceId, clearMic: deviceId == null);
    await _saveString(_kMic, deviceId);
  }

  Future<void> setCameraDevice(String? deviceId) async {
    state = state.copyWith(cameraDeviceId: deviceId, clearCamera: deviceId == null);
    await _saveString(_kCam, deviceId);
  }

  Future<void> setSpeakerDevice(String? deviceId) async {
    state = state.copyWith(speakerDeviceId: deviceId, clearSpeaker: deviceId == null);
    await _saveString(_kSpeaker, deviceId);
  }

  Future<void> setStartWithCameraOff(bool value) async {
    state = state.copyWith(startWithCameraOff: value);
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_kStartCamOff, value);
    } catch (_) {}
  }

  Future<void> setStartWithMicOff(bool value) async {
    state = state.copyWith(startWithMicOff: value);
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_kStartMicOff, value);
    } catch (_) {}
  }

  /// Качество видео. Если звонок активен — применяется сразу (перепубликация
  /// камеры с новыми параметрами), иначе — при следующем звонке.
  Future<void> setVideoQuality(String quality) async {
    if (!kVideoQualities.contains(quality)) return;
    state = state.copyWith(videoQuality: quality);
    await _saveString(_kVideoQuality, quality);
  }

  Future<void> _saveString(String key, String? value) async {
    try {
      final prefs = await SharedPreferences.getInstance();
      if (value == null) {
        await prefs.remove(key);
      } else {
        await prefs.setString(key, value);
      }
    } catch (_) {
      // Не сохранилось — в текущей сессии настройка уже применена.
    }
  }
}