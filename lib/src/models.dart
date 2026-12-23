import 'package:pocketbase/pocketbase.dart';

/// Чат из коллекции `chats` (с раскрытыми `expand.members`).
class Chat {
  const Chat({
    required this.id,
    required this.title,
    required this.memberIds,
    required this.lastMessage,
    required this.lastSenderId,
    required this.updatedAt,
  });

  final String id;

  /// Отображаемое имя: `name` чата или имя собеседника.
  final String title;
  final List<String> memberIds;
  final String lastMessage;
  final String lastSenderId;
  final DateTime updatedAt;

  factory Chat.fromRecord(RecordModel record, String myId) {
    final members = record.get<List<RecordModel>>('expand.members');
    RecordModel? other;
    for (final member in members) {
      if (member.id != myId) {
        other = member;
        break;
      }
    }

    var title = record.getStringValue('name');
    if (title.isEmpty && other != null) {
      title = other.getStringValue('name');
      if (title.isEmpty) {
        // Запасной вариант — часть email до @.
        final email = other.getStringValue('email');
        final at = email.indexOf('@');
        title = at > 0 ? email.substring(0, at) : email;
      }
    }
    if (title.isEmpty) {
      title = 'Чат';
    }

    return Chat(
      id: record.id,
      title: title,
      memberIds: [for (final member in members) member.id],
      lastMessage: record.getStringValue('last_message'),
      lastSenderId: record.getStringValue('last_sender'),
      updatedAt: parseDate(record.getStringValue('updated')),
    );
  }

  /// Копия с изменёнными полями (для слияния realtime-событий).
  Chat copyWith({
    String? title,
    List<String>? memberIds,
    String? lastMessage,
    String? lastSenderId,
    DateTime? updatedAt,
  }) {
    return Chat(
      id: id,
      title: title ?? this.title,
      memberIds: memberIds ?? this.memberIds,
      lastMessage: lastMessage ?? this.lastMessage,
      lastSenderId: lastSenderId ?? this.lastSenderId,
      updatedAt: updatedAt ?? this.updatedAt,
    );
  }
}

/// Сообщение из коллекции `messages`.
class Message {
  const Message({
    required this.id,
    required this.chatId,
    required this.authorId,
    required this.text,
    required this.createdAt,
    this.read = false,
  });

  final String id;
  final String chatId;
  final String authorId;
  final String text;
  final DateTime createdAt;

  /// Прочитано ли сообщение собеседником (✓✓ в пузыре своих сообщений).
  final bool read;

  factory Message.fromRecord(RecordModel record) => Message(
    id: record.id,
    chatId: record.getStringValue('chat'),
    authorId: record.getStringValue('author'),
    text: record.getStringValue('text'),
    createdAt: parseDate(record.getStringValue('created')),
    read: record.getBoolValue('read'),
  );
}

/// Парсит дату PocketBase (`2026-12-22 17:41:23.051Z`) в локальное время.
DateTime parseDate(String value) {
  if (value.isEmpty) {
    return DateTime.now();
  }
  return DateTime.parse(value).toLocal();
}

/// Время в пузыре сообщения: ЧЧ:ММ.
String formatMessageTime(DateTime value) {
  final local = value.toLocal();
  return '${_two(local.hour)}:${_two(local.minute)}';
}

/// Время в списке чатов: сегодня — ЧЧ:ММ, иначе — ДД.ММ[.ГГ].
String formatChatTime(DateTime value) {
  final local = value.toLocal();
  final now = DateTime.now();
  final today = DateTime(now.year, now.month, now.day);
  if (!local.isBefore(today)) {
    return '${_two(local.hour)}:${_two(local.minute)}';
  }
  if (local.year == now.year) {
    return '${_two(local.day)}.${_two(local.month)}';
  }
  return '${_two(local.day)}.${_two(local.month)}.${_two(local.year % 100)}';
}

String _two(int n) => n.toString().padLeft(2, '0');
