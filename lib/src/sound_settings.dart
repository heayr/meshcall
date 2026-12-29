import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Вариант звука (рингтон / уведомление). [id] — имя файла без расширения:
/// asset `assets/sounds/<id>.wav` (рингтон в приложении) и raw-ресурс
/// `res/raw/<id>.wav` (звук Android-уведомления).
class SoundOption {
  const SoundOption(this.id, this.label);

  final String id;
  final String label;
}

/// Встроенные звуки. null в настройках = системный звук по умолчанию.
const List<SoundOption> kSoundOptions = [
  SoundOption('ringtone', 'Тёплая мелодия'),
  SoundOption('bell', 'Колокольчик'),
  SoundOption('chime', 'Перелив'),
  SoundOption('soft', 'Тихий'),
];

/// Путь asset-файла рингтона по id.
String ringtoneAsset(String id) => 'sounds/$id.wav';

class SoundSettings {
  const SoundSettings({
    this.ringtone = 'ringtone',
    this.notifySound,
    this.quietEnabled = false,
    this.quietFromMinutes = 22 * 60,
    this.quietToMinutes = 8 * 60,
  });

  /// Id выбранного рингтона входящего вызова (см. [kSoundOptions]).
  final String ringtone;

  /// Id звука уведомления о сообщении; null — системный по умолчанию.
  final String? notifySound;

  /// Тихие часы: в интервал [quietFromMinutes, quietToMinutes) уведомления
  /// приходят без звука. Интервал может переходить через полночь.
  final bool quietEnabled;
  final int quietFromMinutes;
  final int quietToMinutes;

  /// Минуты от полуночи → «HH:mm».
  static String formatMinutes(int minutes) {
    final h = (minutes ~/ 60) % 24;
    final m = minutes % 60;
    return '${h.toString().padLeft(2, '0')}:${m.toString().padLeft(2, '0')}';
  }

  /// Сейчас ли тихие часы?
  bool isQuietAt(DateTime now) {
    if (!quietEnabled) return false;
    final m = now.hour * 60 + now.minute;
    if (quietFromMinutes == quietToMinutes) return false;
    if (quietFromMinutes < quietToMinutes) {
      return m >= quietFromMinutes && m < quietToMinutes;
    }
    // Интервал через полночь (например 22:00–08:00).
    return m >= quietFromMinutes || m < quietToMinutes;
  }

  SoundSettings copyWith({
    String? ringtone,
    String? notifySound,
    bool clearNotify = false,
    bool? quietEnabled,
    int? quietFromMinutes,
    int? quietToMinutes,
  }) {
    return SoundSettings(
      ringtone: ringtone ?? this.ringtone,
      notifySound: clearNotify ? null : (notifySound ?? this.notifySound),
      quietEnabled: quietEnabled ?? this.quietEnabled,
      quietFromMinutes: quietFromMinutes ?? this.quietFromMinutes,
      quietToMinutes: quietToMinutes ?? this.quietToMinutes,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is SoundSettings &&
      other.ringtone == ringtone &&
      other.notifySound == notifySound &&
      other.quietEnabled == quietEnabled &&
      other.quietFromMinutes == quietFromMinutes &&
      other.quietToMinutes == quietToMinutes;

  @override
  int get hashCode => Object.hash(
    ringtone,
    notifySound,
    quietEnabled,
    quietFromMinutes,
    quietToMinutes,
  );
}

final soundSettingsProvider = NotifierProvider<SoundSettingsNotifier, SoundSettings>(
  SoundSettingsNotifier.new,
);

class SoundSettingsNotifier extends Notifier<SoundSettings> {
  static const _kRingtone = 'sound_ringtone';
  static const _kNotify = 'sound_notify';
  static const _kQuietEnabled = 'quiet_enabled';
  static const _kQuietFrom = 'quiet_from_minutes';
  static const _kQuietTo = 'quiet_to_minutes';

  @override
  SoundSettings build() {
    unawaited(_load());
    return const SoundSettings();
  }

  Future<void> _load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      state = SoundSettings(
        ringtone: prefs.getString(_kRingtone) ?? 'ringtone',
        notifySound: prefs.getString(_kNotify),
        quietEnabled: prefs.getBool(_kQuietEnabled) ?? false,
        quietFromMinutes: prefs.getInt(_kQuietFrom) ?? 22 * 60,
        quietToMinutes: prefs.getInt(_kQuietTo) ?? 8 * 60,
      );
    } catch (_) {
      // Без prefs — дефолты.
    }
  }

  Future<void> setRingtone(String id) async {
    state = state.copyWith(ringtone: id);
    await _saveString(_kRingtone, id);
  }

  Future<void> setNotifySound(String? id) async {
    state = state.copyWith(notifySound: id, clearNotify: id == null);
    await _saveString(_kNotify, id);
  }

  Future<void> setQuietEnabled(bool value) async {
    state = state.copyWith(quietEnabled: value);
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_kQuietEnabled, value);
    } catch (_) {}
  }

  Future<void> setQuietRange(int fromMinutes, int toMinutes) async {
    state = state.copyWith(quietFromMinutes: fromMinutes, quietToMinutes: toMinutes);
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setInt(_kQuietFrom, fromMinutes);
      await prefs.setInt(_kQuietTo, toMinutes);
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
