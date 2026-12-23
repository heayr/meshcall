import 'dart:convert';

import 'package:material_ui/material_ui.dart';

/// Пара цветов аватара: фон и инициалы (из старого Rust-проекта).
class AvatarPalette {
  const AvatarPalette({required this.bg, required this.fg});

  final Color bg;
  final Color fg;
}

/// 7 цветов аватарок — те же RGB, что в apps/voice/src/ui/widgets.rs.
const kAvatarPalette = <AvatarPalette>[
  AvatarPalette(bg: Color(0xFF2E7D7A), fg: Color(0xFFE8FAF7)), // teal
  AvatarPalette(bg: Color(0xFFB56A3C), fg: Color(0xFFFFF4EA)), // orange
  AvatarPalette(bg: Color(0xFF6C5FA8), fg: Color(0xFFF0EEFF)), // violet
  AvatarPalette(bg: Color(0xFF3D6E9E), fg: Color(0xFFE9F5FF)), // blue
  AvatarPalette(bg: Color(0xFF3E7C59), fg: Color(0xFFE8FAF0)), // green
  AvatarPalette(bg: Color(0xFF9C547B), fg: Color(0xFFFFEEF8)), // rose
  AvatarPalette(bg: Color(0xFF4C5B6E), fg: Color(0xFFEEF4FA)), // slate
];

/// FNV-1a-хеш строки (UTF-8) → индекс палитры [0..kAvatarPalette.length).
int avatarIndexFor(String label) {
  var hash = 0x811c9dc5; // offset basis
  for (final byte in utf8.encode(label)) {
    hash ^= byte;
    hash = (hash * 0x01000193) & 0xFFFFFFFF; // prime
  }
  return hash % kAvatarPalette.length;
}

/// Инициалы: первые буквы до 2 слов (как `initials()` в Rust).
String initialsFor(String name) {
  final trimmed = name.trim();
  final words = trimmed.split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
  final buffer = StringBuffer();
  for (final word in words.take(2)) {
    buffer.write(String.fromCharCode(word.runes.first).toUpperCase());
  }
  if (buffer.isEmpty) {
    if (trimmed.isEmpty) return '?';
    return String.fromCharCode(trimmed.runes.first).toUpperCase();
  }
  return buffer.toString();
}
