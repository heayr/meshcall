import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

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
  });

  final String? micDeviceId;
  final String? cameraDeviceId;
  final String? speakerDeviceId;

  /// Начинать звонок с выключенной камерой (собеседник увидит заглушку).
  final bool startWithCameraOff;

  /// Начинать звонок с выключенным микрофоном.
  final bool startWithMicOff;

  MediaSettings copyWith({
    String? micDeviceId,
    String? cameraDeviceId,
    String? speakerDeviceId,
    bool clearMic = false,
    bool clearCamera = false,
    bool clearSpeaker = false,
    bool? startWithCameraOff,
    bool? startWithMicOff,
  }) {
    return MediaSettings(
      micDeviceId: clearMic ? null : (micDeviceId ?? this.micDeviceId),
      cameraDeviceId: clearCamera ? null : (cameraDeviceId ?? this.cameraDeviceId),
      speakerDeviceId: clearSpeaker ? null : (speakerDeviceId ?? this.speakerDeviceId),
      startWithCameraOff: startWithCameraOff ?? this.startWithCameraOff,
      startWithMicOff: startWithMicOff ?? this.startWithMicOff,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is MediaSettings &&
      other.micDeviceId == micDeviceId &&
      other.cameraDeviceId == cameraDeviceId &&
      other.speakerDeviceId == speakerDeviceId &&
      other.startWithCameraOff == startWithCameraOff &&
      other.startWithMicOff == startWithMicOff;

  @override
  int get hashCode => Object.hash(
    micDeviceId,
    cameraDeviceId,
    speakerDeviceId,
    startWithCameraOff,
    startWithMicOff,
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
      );
    } catch (_) {
      // Без prefs — дефолты.
    }
  }

  static String? _nullIfEmpty(String? v) => (v == null || v.isEmpty) ? null : v;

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