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

/// Контакт из коллекции `contacts` (с раскрытым `expand.contact`).
class Contact {
  const Contact({
    required this.id,
    required this.userId,
    required this.name,
    required this.email,
    this.phone = '',
  });

  /// Id записи контакта (не пользователя).
  final String id;

  /// Id пользователя-контакта.
  final String userId;
  final String name;
  final String email;

  /// Номер телефона (виден всем аутентифицированным — для поиска).
  final String phone;

  factory Contact.fromRecord(RecordModel record) {
    // expand.contact — одиночная relation; без него имя берём из email.
    final expand = record.data['expand'];
    RecordModel? user;
    if (expand is Map && expand['contact'] is Map) {
      user = RecordModel.fromJson(
        Map<String, dynamic>.from(expand['contact'] as Map),
      );
    }
    var name = user?.getStringValue('name') ?? '';
    final email = user?.getStringValue('email') ?? '';
    if (name.isEmpty) {
      final at = email.indexOf('@');
      name = at > 0 ? email.substring(0, at) : email;
    }
    return Contact(
      id: record.id,
      userId: record.getStringValue('contact'),
      name: name.isEmpty ? 'Контакт' : name,
      email: email,
      phone: user?.getStringValue('phone') ?? '',
    );
  }
}

/// Пользователь для выбора в списке (поиск контактов / новый чат).
class UserOption {
  const UserOption({
    required this.id,
    required this.name,
    required this.email,
    this.phone = '',
  });

  final String id;
  final String name;
  final String email;

  /// Номер телефона (виден всем аутентифицированным — для поиска).
  final String phone;

  factory UserOption.fromRecord(RecordModel record) {
    var name = record.getStringValue('name');
    final email = record.getStringValue('email');
    if (name.isEmpty) {
      final at = email.indexOf('@');
      name = at > 0 ? email.substring(0, at) : email;
    }
    return UserOption(
      id: record.id,
      name: name,
      email: email,
      phone: record.getStringValue('phone'),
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
    this.voiceFile = '',
    this.voiceSec = 0,
  });

  final String id;
  final String chatId;
  final String authorId;
  final String text;
  final DateTime createdAt;

  /// Прочитано ли сообщение собеседником (✓✓ в пузыре своих сообщений).
  final bool read;

  /// Имя голосового файла (поле PB `voice`); '' — обычное текстовое.
  final String voiceFile;

  /// Длительность голосового сообщения в секундах.
  final int voiceSec;

  bool get isVoice => voiceFile.isNotEmpty;

  factory Message.fromRecord(RecordModel record) => Message(
    id: record.id,
    chatId: record.getStringValue('chat'),
    authorId: record.getStringValue('author'),
    text: record.getStringValue('text'),
    createdAt: parseDate(record.getStringValue('created')),
    read: record.getBoolValue('read'),
    voiceFile: record.getStringValue('voice'),
    voiceSec: record.getIntValue('voice_sec'),
  );
}

/// Парсит дату PocketBase (`2026-12-22 17:41:23.051Z`) в локальное время.
DateTime parseDate(String value) {
  if (value.isEmpty) {
    return DateTime.now();
  }
  return DateTime.parse(value).toLocal();
}

/// Длительность голосового в пузыре: М:СС.
String formatVoiceDuration(int seconds) {
  final m = seconds ~/ 60;
  final s = seconds % 60;
  return '$m:${s.toString().padLeft(2, '0')}';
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
