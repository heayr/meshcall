import 'package:flutter_test/flutter_test.dart';
import 'package:pocketbase/pocketbase.dart';

import 'package:meshcall2/src/models.dart';
import 'package:meshcall2/src/palette.dart';

RecordModel chatRecord({bool withExpand = true}) => RecordModel.fromJson({
  'id': 'chat1',
  'name': '',
  'last_message': 'Привет!',
  'last_sender': 'user2',
  'created': '2026-12-22 17:40:00.000Z',
  'updated': '2026-12-22 17:41:23.051Z',
  if (withExpand)
    'expand': {
      'members': [
        {'id': 'user1', 'name': 'Тест 1', 'email': 'test1@meshcall.local'},
        {'id': 'user2', 'name': 'Тест 2', 'email': 'test2@meshcall.local'},
      ],
    },
});

void main() {
  group('Chat.fromRecord', () {
    test('имя — собеседник (не я), участники раскрываются', () {
      final chat = Chat.fromRecord(chatRecord(), 'user1');
      expect(chat.id, 'chat1');
      expect(chat.title, 'Тест 2');
      expect(chat.memberIds, ['user1', 'user2']);
      expect(chat.lastMessage, 'Привет!');
      expect(chat.lastSenderId, 'user2');
    });

    test('имя чата приоритетнее имени собеседника', () {
      final record = chatRecord()..data['name'] = 'Команда';
      expect(Chat.fromRecord(record, 'user1').title, 'Команда');
    });

    test('без expand.members — запасное имя и пустые участники', () {
      final chat = Chat.fromRecord(chatRecord(withExpand: false), 'user1');
      expect(chat.memberIds, isEmpty);
      expect(chat.title, 'Чат');
    });

    test('copyWith обновляет только превью и время', () {
      final chat = Chat.fromRecord(chatRecord(), 'user1');
      final merged = chat.copyWith(lastMessage: 'Новое', lastSenderId: 'user1');
      expect(merged.title, chat.title);
      expect(merged.memberIds, chat.memberIds);
      expect(merged.lastMessage, 'Новое');
      expect(merged.lastSenderId, 'user1');
    });
  });

  group('Message.fromRecord', () {
    test('парсит поля сообщения', () {
      final record = RecordModel.fromJson({
        'id': 'msg1',
        'chat': 'chat1',
        'author': 'user1',
        'text': 'Привет!',
        'created': '2026-12-22 17:41:23.051Z',
      });
      final message = Message.fromRecord(record);
      expect(message.id, 'msg1');
      expect(message.chatId, 'chat1');
      expect(message.authorId, 'user1');
      expect(message.text, 'Привет!');
      expect(message.createdAt.isUtc, isNot(isTrue)); // локальное время
    });
  });

  group('Contact.fromRecord', () {
    test('имя и email из expand.contact', () {
      final record = RecordModel.fromJson({
        'id': 'c1',
        'owner': 'user1',
        'contact': 'user2',
        'expand': {
          'contact': {
            'id': 'user2',
            'name': 'Тест 2',
            'email': 'test2@meshcall.local',
          },
        },
      });
      final contact = Contact.fromRecord(record);
      expect(contact.id, 'c1');
      expect(contact.userId, 'user2');
      expect(contact.name, 'Тест 2');
      expect(contact.email, 'test2@meshcall.local');
    });

    test('без expand — имя из email до @', () {
      final record = RecordModel.fromJson({
        'id': 'c2',
        'owner': 'user1',
        'contact': 'user3',
      });
      final contact = Contact.fromRecord(record);
      expect(contact.userId, 'user3');
      expect(contact.name, 'Контакт'); // email пуст — запасное имя
    });
  });

  group('palette', () {
    test('avatarIndexFor детерминирован и в диапазоне', () {
      for (final name in ['Тест 1', 'Тест 2', 'Тест 3', 'Alice', 'Борис', '']) {
        final index = avatarIndexFor(name);
        expect(index, avatarIndexFor(name));
        expect(index, inInclusiveRange(0, kAvatarPalette.length - 1));
      }
    });

    test('initialsFor — первые буквы до 2 слов', () {
      expect(initialsFor('Тест 1'), 'Т1');
      expect(initialsFor('Иван Петров'), 'ИП');
      expect(initialsFor('alice'), 'A');
      expect(initialsFor('  '), '?');
    });
  });
}
