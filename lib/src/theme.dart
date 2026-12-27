import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Seed-цвет Meshcall (teal из мокапов FigCraft).
const Color kSeedColor = Color(0xFF2E7D7A);

/// Выбранная тема (системная/светлая/тёмная), хранится в SharedPreferences.
final themeModeProvider = NotifierProvider<ThemeModeNotifier, ThemeMode>(
  ThemeModeNotifier.new,
);

class ThemeModeNotifier extends Notifier<ThemeMode> {
  static const _key = 'theme_mode';

  @override
  ThemeMode build() {
    unawaited(_load());
    return ThemeMode.system;
  }

  Future<void> _load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      state = parse(prefs.getString(_key));
    } catch (_) {
      // Без prefs — системная тема.
    }
  }

  /// Применить и сохранить тему.
  Future<void> select(ThemeMode mode) async {
    state = mode;
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_key, mode.name);
    } catch (_) {
      // Не сохранилось — в текущей сессии тема уже применена.
    }
  }

  static ThemeMode parse(String? value) => switch (value) {
    'light' => ThemeMode.light,
    'dark' => ThemeMode.dark,
    _ => ThemeMode.system,
  };
}

ThemeData buildLightTheme() =>
    _buildTheme(ColorScheme.fromSeed(seedColor: kSeedColor));

ThemeData buildDarkTheme() => _buildTheme(
  ColorScheme.fromSeed(seedColor: kSeedColor, brightness: Brightness.dark),
);

ThemeData _buildTheme(ColorScheme scheme) {
  return ThemeData(
    colorScheme: scheme,
    splashFactory: InkSparkle.splashFactory,
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide.none,
      ),
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 16),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size.fromHeight(52),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
        textStyle: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      // Важно: не Size.fromHeight (это бесконечная минимальная ширина),
      // иначе TextButton в Row ломает раскладку/становится невидимым.
      style: TextButton.styleFrom(minimumSize: const Size(0, 48)),
    ),
  );
}
