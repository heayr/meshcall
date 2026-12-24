import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pocketbase/pocketbase.dart';

import 'package:meshcall2/src/auth_controller.dart';
import 'package:meshcall2/src/models.dart';
import 'package:meshcall2/src/theme.dart';
import 'package:meshcall2/src/user_search.dart';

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

  group('Группы и приватный поиск', () {
    test('названная группа из 2 участников — isGroup (владелец/имя)', () {
      final record = RecordModel.fromJson({
        'id': 'g1',
        'name': 'Семья',
        'owner': 'me',
        'members': ['me', 'u2'],
        'expand': {
          'members': [
            {'id': 'me', 'name': 'Я', 'username': 'me'},
            {'id': 'u2', 'name': 'Тест 2', 'username': 'test2'},
          ],
        },
      });
      final chat = Chat.fromRecord(record, 'me');
      expect(chat.isGroup, isTrue);
      expect(chat.title, 'Семья');
      expect(chat.ownerId, 'me');
    });

    test('canSearchUsers: только осмысленный логин или полный телефон', () {
      expect(canSearchUsers(''), isFalse);
      expect(canSearchUsers('abc'), isFalse);
      expect(canSearchUsers('@abc'), isFalse);
      expect(canSearchUsers('test1'), isTrue);
      expect(canSearchUsers('@test1'), isTrue);
      expect(canSearchUsers('+7 999'), isFalse);
      expect(canSearchUsers('+7 (999) 123-45-67'), isTrue);
    });

    test('UserOption.fromJson из ответа find-users', () {
      final user = UserOption.fromJson({
        'id': 'u1',
        'name': '',
        'username': 'ivan',
        'avatar': 'a.png',
      });
      expect(user.id, 'u1');
      expect(user.name, 'ivan');
      expect(user.username, 'ivan');
      expect(user.avatarFile, 'a.png');
    });

    test('validatePhone: пусто или 10–15 цифр', () {
      expect(validatePhone(''), isNull);
      expect(validatePhone('+7 (999) 123-45-67'), isNull);
      expect(validatePhone('8 999 123 45 67'), isNull);
      expect(validatePhone('12345'), isNotNull);
      expect(validatePhone('телефон'), isNotNull);
      expect(validatePhone('+7 999 123 45 67 89 01 2'), isNotNull);
    });
  });

  group('CallHistoryEntry', () {
    RecordModel callRecord({
      required String status,
      String acceptedAt = '',
      String caller = 'me',
      String callee = 'peer',
    }) => RecordModel.fromJson({
      'id': 'c1',
      'chat': 'chat1',
      'caller': caller,
      'callee': callee,
      'status': status,
      'created': '2026-12-24 15:00:00.000Z',
      'updated': '2026-12-24 15:02:05.000Z',
      'accepted_at': acceptedAt,
      'expand': {
        'caller': {
          'id': 'me',
          'name': 'Я',
          'username': 'me',
          'avatar': '',
        },
        'callee': {
          'id': 'peer',
          'name': 'Пётр',
          'username': 'petr',
          'avatar': 'p.png',
        },
      },
    });

    test('входящий пропущенный', () {
      final e = CallHistoryEntry.fromRecord(
        callRecord(status: 'ended', caller: 'peer', callee: 'me'),
        'me',
      );
      expect(e.isOutgoing, isFalse);
      expect(e.isMissed, isTrue);
      expect(e.label, 'Пропущенный');
      expect(e.peerName, 'Я');
      expect(e.duration, isNull);
    });

    test('исходящий принятый: длительность и метка', () {
      final e = CallHistoryEntry.fromRecord(
        callRecord(
          status: 'ended',
          acceptedAt: '2026-12-24 15:00:05.000Z',
        ),
        'me',
      );
      expect(e.isOutgoing, isTrue);
      expect(e.isAnswered, isTrue);
      expect(e.label, 'Исходящий');
      expect(e.peerId, 'peer');
      expect(e.peerName, 'Пётр');
      expect(e.peerAvatar, 'p.png');
      expect(e.duration, const Duration(minutes: 2));
    });

    test('отклонённый и исходящий без ответа', () {
      final declined = CallHistoryEntry.fromRecord(
        callRecord(status: 'declined'),
        'me',
      );
      expect(declined.label, 'Отклонён');
      final noAnswer = CallHistoryEntry.fromRecord(
        callRecord(status: 'ended'),
        'me',
      );
      expect(noAnswer.isUnansweredOutgoing, isTrue);
      expect(noAnswer.label, 'Нет ответа');
    });
  });

  group('formatPbDate', () {
    test('формат даты PocketBase в UTC', () {
      final d = DateTime.utc(2026, 12, 24, 15, 0, 5, 7);
      expect(formatPbDate(d), '2026-12-24 15:00:05.007Z');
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
