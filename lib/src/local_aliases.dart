import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'auth_controller.dart';

/// Локальные псевдонимы контактов (для себя).
///
/// Позволяет переименовать контакт только для текущего пользователя,
/// не меняя имя для других. Хранится в SharedPreferences под ключом
/// `contact_aliases_<currentUserId>` — один ключ на аккаунт, внутри map userId→alias.
class LocalAliases {
  static const _prefix = 'contact_aliases_';

  final String _currentUserId;
  Map<String, String> _aliases = {};

  LocalAliases(this._currentUserId) {
    _load();
  }

  Future<void> _load() async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_prefix$_currentUserId';
    final stored = prefs.getString(key);
    if (stored == null || stored.isEmpty) return;

    try {
      // Формат: "contactId1:alias1|contactId2:alias2"
      final map = <String, String>{};
      for (final pair in stored.split('|')) {
        final parts = pair.split(':');
        if (parts.length == 2) {
          map[parts[0]] = parts[1];
        }
      }
      _aliases = map;
    } catch (_) {
      // Повреждённые данные — игнорируем.
    }
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_prefix$_currentUserId';
    final encoded = _aliases.entries.map((e) => '${e.key}:${e.value}').join('|');
    await prefs.setString(key, encoded);
  }

  /// Получить псевдоним для контакта (или null, если не задан).
  String? getAlias(String contactUserId) {
    return _aliases[contactUserId];
  }

  /// Установить псевдоним для контакта.
  Future<void> setAlias(String contactUserId, String alias) async {
    _aliases = {..._aliases, contactUserId: alias};
    await _save();
  }

  /// Удалить псевдоним для контакта.
  Future<void> removeAlias(String contactUserId) async {
    final next = Map<String, String>.from(_aliases);
    next.remove(contactUserId);
    _aliases = next;
    await _save();
  }

  /// Получить отображаемое имя: псевдоним если есть, иначе оригинальное.
  String getDisplayName(String contactUserId, String originalName) {
    return getAlias(contactUserId) ?? originalName;
  }
}

/// Провайдер локальных псевдонимов для текущего пользователя.
/// Key = current user ID (один провайдер на весь аккаунт).
final localAliasesProvider = Provider<LocalAliases>((ref) {
  final auth = ref.watch(authControllerProvider);
  return LocalAliases(auth.id);
});