import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'auth_controller.dart';

/// Локальные псевдонимы контактов (для себя).
///
/// Позволяет переименовать контакт только для текущего пользователя,
/// не меняя имя для других. Хранится в SharedPreferences под ключом
/// `contact_aliases_<currentUserId>` — один ключ на аккаунт, внутри map userId→alias.
class LocalAliasesNotifier extends Notifier<Map<String, String>> {
  static const _prefix = 'contact_aliases_';

  late final String _currentUserId;

  @override
  Map<String, String> build() {
    final auth = ref.watch(authControllerProvider);
    _currentUserId = auth.id;
    _load();
    return {};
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
      state = map;
    } catch (_) {
      // Повреждённые данные — игнорируем.
    }
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_prefix$_currentUserId';
    final encoded = state.entries.map((e) => '${e.key}:${e.value}').join('|');
    await prefs.setString(key, encoded);
  }

  /// Получить псевдоним для контакта (или null, если не задан).
  String? getAlias(String contactUserId) {
    return state[contactUserId];
  }

  /// Установить псевдоним для контакта.
  Future<void> setAlias(String contactUserId, String alias) async {
    state = {...state, contactUserId: alias};
    await _save();
  }

  /// Удалить псевдоним для контакта.
  Future<void> removeAlias(String contactUserId) async {
    final next = Map<String, String>.from(state);
    next.remove(contactUserId);
    state = next;
    await _save();
  }
}

/// Провайдер локальных псевдонимов для текущего пользователя.
final localAliasesProvider =
    NotifierProvider<LocalAliasesNotifier, Map<String, String>>(
  LocalAliasesNotifier.new,
);