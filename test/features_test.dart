import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pocketbase/pocketbase.dart';

import 'package:meshcall2/src/auth_controller.dart';
import 'package:meshcall2/src/models.dart';
import 'package:meshcall2/src/theme.dart';

RecordModel _chatRecord(String name, List<Map<String, String>> members) =>
    RecordModel.fromJson({
      'id': 'chat1',
      'name': name,
      'last_message': '',
      'last_sender': '',
      'created': '2026-12-22 17:40:00.000Z',
      'updated': '2026-12-22 17:41:23.051Z',
      'members': [for (final m in members) m['id']],
      'expand': {'members': members},
    });

void main() {
  group('Chat', () {
    test('личный чат (2 участника) — не групповой', () {
      final chat = Chat.fromRecord(
        _chatRecord('', [
          {'id': 'me', 'name': 'Я', 'username': 'me'},
          {'id': 'u2', 'name': 'Тест 2', 'username': 'test2'},
        ]),
        'me',
      );
      expect(chat.isGroup, isFalse);
      expect(chat.title, 'Тест 2');
      expect(chat.otherId, 'u2');
    });

    test('групповой чат (3+ участника) — isGroup', () {
      final chat = Chat.fromRecord(
        _chatRecord('Тест 1', [
          {'id': 'me', 'name': 'Я', 'username': 'me'},
          {'id': 'u2', 'name': 'Тест 2', 'username': 'test2'},
          {'id': 'u3', 'name': 'Тест 3', 'username': 'test3'},
        ]),
        'me',
      );
      expect(chat.isGroup, isTrue);
      expect(chat.memberIds, ['me', 'u2', 'u3']);
      expect(chat.title, 'Тест 1');
    });
  });

  group('validateChatName', () {
    test('пустое имя допустимо (сброс к имени собеседника)', () {
      expect(validateChatName(''), isNull);
      expect(validateChatName('   '), isNull);
    });

    test('до 64 символов включительно', () {
      expect(validateChatName('а' * 64), isNull);
      expect(validateChatName('а' * 65), isNotNull);
    });
  });

  group('validateUsername', () {
    test('латиница и кириллица, цифры, подчёркивание', () {
      expect(validateUsername('test_user1'), isNull);
      expect(validateUsername('кирилlica'), isNull);
      expect(validateUsername('Иван_Петров'), isNull);
      expect(validateUsername('АлексейЁ'), isNull);
    });

    test('слишком короткий/длинный/недопустимые символы', () {
      expect(validateUsername(''), isNotNull);
      expect(validateUsername('abc'), isNotNull);
      expect(validateUsername('a' * 33), isNotNull);
      expect(validateUsername('bad name'), isNotNull);
      expect(validateUsername('имя!'), isNotNull);
    });
  });

  group('ThemeModeNotifier.parse', () {
    test('значения и запасной вариант', () {
      expect(ThemeModeNotifier.parse('light'), ThemeMode.light);
      expect(ThemeModeNotifier.parse('dark'), ThemeMode.dark);
      expect(ThemeModeNotifier.parse('system'), ThemeMode.system);
      expect(ThemeModeNotifier.parse(null), ThemeMode.system);
      expect(ThemeModeNotifier.parse('unknown'), ThemeMode.system);
    });
  });
}
