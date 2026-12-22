import 'package:material_ui/material_ui.dart';

/// Seed-цвет Meshcall (teal из мокапов FigCraft).
const Color kSeedColor = Color(0xFF2E7D7A);

ThemeData buildLightTheme() => _buildTheme(ColorScheme.fromSeed(seedColor: kSeedColor));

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
      style: TextButton.styleFrom(minimumSize: const Size.fromHeight(48)),
    ),
  );
}
