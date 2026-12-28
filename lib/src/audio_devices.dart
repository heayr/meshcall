import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart' as rtc;

/// Применяет выбранные в настройках устройства ввода/вывода к WebRTC ADM.
///
/// `RoomOptions.defaultAudioOutputOptions.deviceId` в livekit_client на
/// нативных платформах игнорируется (`setSinkId` — no-op вне web), поэтому
/// выбор наушников/динамика нужно передать в ADM явно через
/// [rtc.Helper.selectAudioOutput]. Без этого Windows сама выбирает устройство
/// воспроизведения (часто динамики ноутбука, а не наушники).
///
/// Вызывается до подключения к комнате и после него (до публикации треков):
/// на Windows `SetPlayoutDevice`/`SetRecordingDevice` должны примениться до
/// инициализации аудио-движка, а повторный вызов подхватывает устройства,
/// появившиеся/переподключившиеся между звонками. Ошибки не критичны — если
/// сохранённое устройство недоступно, остаётся системное по умолчанию.
Future<void> applyAudioDevices({
  String? micDeviceId,
  String? speakerDeviceId,
}) async {
  if (kIsWeb) return;
  if (Platform.isAndroid || Platform.isIOS) return;

  if (speakerDeviceId != null && speakerDeviceId.isNotEmpty) {
    try {
      await rtc.Helper.selectAudioOutput(speakerDeviceId)
          .timeout(const Duration(seconds: 3));
      debugPrint('audio: selectAudioOutput ok ($speakerDeviceId)');
    } catch (e) {
      debugPrint('audio: selectAudioOutput failed ($speakerDeviceId): $e');
    }
  }
  if (micDeviceId != null && micDeviceId.isNotEmpty) {
    try {
      await rtc.Helper.selectAudioInput(micDeviceId)
          .timeout(const Duration(seconds: 3));
      debugPrint('audio: selectAudioInput ok ($micDeviceId)');
    } catch (e) {
      debugPrint('audio: selectAudioInput failed ($micDeviceId): $e');
    }
  }
}
