import 'package:pocketbase/pocketbase.dart';

import 'pb.dart';

/// Чат из коллекции `chats` (с раскрытыми `expand.members`).
class Chat {
  const Chat({
    required this.id,
    required this.title,
    required this.memberIds,
    required this.lastMessage,
    required this.lastSenderId,
    required this.updatedAt,
    this.otherId = '',
    this.avatarFile = '',
    this.name = '',
    this.ownerId = '',
  });

  final String id;

  /// Отображаемое имя: `name` чата или имя собеседника.
  final String title;

  /// Исходное поле `chats.name` ('' — личный чат без названия).
  final String name;

  /// Id создателя группы (поле `chats.owner`); '' — старый чат.
  final String ownerId;
  final List<String> memberIds;

  /// Id собеседника (второй участник) — для аватарки/звонка.
  final String otherId;
  final String lastMessage;
  final String lastSenderId;
  final DateTime updatedAt;

  /// Имя файла аватара собеседника (пусто — показываем инициалы).
  final String avatarFile;

  /// Групповой чат: названный/созданный как группа (даже 1–2 участника)
  /// либо больше двух участников. У группы можно сменить название/покинуть.
  bool get isGroup => ownerId.isNotEmpty || name.isNotEmpty || memberIds.length > 2;

  factory Chat.fromRecord(RecordModel record, String myId) {
    final members = record.get<List<RecordModel>>('expand.members');
    RecordModel? other;
    for (final member in members) {
      if (member.id != myId) {
        other = member;
        break;
      }
    }

    final rawName = record.getStringValue('name');
    var title = rawName;
    if (title.isEmpty && other != null) {
      title = other.getStringValue('name');
      if (title.isEmpty) {
        // Запасной вариант — логин (username).
        title = other.getStringValue('username');
      }
    }
    if (title.isEmpty) {
      title = 'Чат';
    }

    return Chat(
      id: record.id,
      title: title,
      name: rawName,
      ownerId: record.getStringValue('owner'),
      memberIds: [for (final member in members) member.id],
      otherId: other?.id ?? '',
      lastMessage: record.getStringValue('last_message'),
      lastSenderId: record.getStringValue('last_sender'),
      updatedAt: parseDate(record.getStringValue('updated')),
      avatarFile: other?.getStringValue('avatar') ?? '',
    );
  }

  /// Копия с изменёнными полями (для слияния realtime-событий).
  Chat copyWith({
    String? title,
    String? name,
    String? ownerId,
    List<String>? memberIds,
    String? otherId,
    String? lastMessage,
    String? lastSenderId,
    DateTime? updatedAt,
    String? avatarFile,
  }) {
    return Chat(
      id: id,
      title: title ?? this.title,
      name: name ?? this.name,
      ownerId: ownerId ?? this.ownerId,
      memberIds: memberIds ?? this.memberIds,
      otherId: otherId ?? this.otherId,
      lastMessage: lastMessage ?? this.lastMessage,
      lastSenderId: lastSenderId ?? this.lastSenderId,
      updatedAt: updatedAt ?? this.updatedAt,
      avatarFile: avatarFile ?? this.avatarFile,
    );
  }
}

/// Контакт из коллекции `contacts` (с раскрытым `expand.contact`).
class Contact {
  const Contact({
    required this.id,
    required this.userId,
    required this.name,
    required this.username,
    this.phone = '',
    this.avatarFile = '',
  });

  /// Id записи контакта (не пользователя).
  final String id;

  /// Id пользователя-контакта.
  final String userId;
  final String name;

  /// Логин (username) — для отображения и поиска.
  final String username;

  /// Номер телефона (виден всем аутентифицированным — для поиска).
  final String phone;

  /// Имя файла аватара пользователя (пусто — инициалы).
  final String avatarFile;

  factory Contact.fromRecord(RecordModel record) {
    // expand.contact — одиночная relation; без него имя берём из логина.
    final expand = record.data['expand'];
    RecordModel? user;
    if (expand is Map && expand['contact'] is Map) {
      user = RecordModel.fromJson(
        Map<String, dynamic>.from(expand['contact'] as Map),
      );
    }
    var name = user?.getStringValue('name') ?? '';
    final username = user?.getStringValue('username') ?? '';
    if (name.isEmpty) {
      name = username;
    }
    return Contact(
      id: record.id,
      userId: record.getStringValue('contact'),
      name: name.isEmpty ? 'Контакт' : name,
      username: username,
      phone: user?.getStringValue('phone') ?? '',
      avatarFile: user?.getStringValue('avatar') ?? '',
    );
  }
}

/// Пользователь для выбора в списке (поиск контактов / новый чат).
class UserOption {
  const UserOption({
    required this.id,
    required this.name,
    required this.username,
    this.phone = '',
    this.avatarFile = '',
  });

  final String id;
  final String name;

  /// Логин (username) — для отображения и поиска.
  final String username;

  /// Номер телефона (виден всем аутентифицированным — для поиска).
  final String phone;

  /// Имя файла аватара (пусто — инициалы).
  final String avatarFile;

  factory UserOption.fromRecord(RecordModel record) {
    var name = record.getStringValue('name');
    final username = record.getStringValue('username');
    if (name.isEmpty) {
      name = username;
    }
    return UserOption(
      id: record.id,
      name: name,
      username: username,
      phone: record.getStringValue('phone'),
      avatarFile: record.getStringValue('avatar'),
    );
  }

  /// Из ответа серверного поиска `/api/meshcall/find-users`
  /// (id, name, username, avatar).
  factory UserOption.fromJson(Map<String, dynamic> json) {
    final username = (json['username'] ?? '').toString();
    var name = (json['name'] ?? '').toString();
    if (name.isEmpty) name = username;
    return UserOption(
      id: (json['id'] ?? '').toString(),
      name: name,
      username: username,
      phone: (json['phone'] ?? '').toString(),
      avatarFile: (json['avatar'] ?? '').toString(),
    );
  }
}

/// Сторис из коллекции `stories` (живёт 24 часа, «как в Telegram»).
class Story {
  const Story({
    required this.id,
    required this.authorId,
    required this.file,
    required this.created,
  });

  final String id;
  final String authorId;

  /// Имя файла изображения (поле PB `file`).
  final String file;
  final DateTime created;

  factory Story.fromRecord(RecordModel record) => Story(
    id: record.id,
    authorId: record.getStringValue('author'),
    file: record.getStringValue('file'),
    created: parseDate(record.getStringValue('created')),
  );
}

/// Автор сторис — данные пользователя из `expand.author` (для кружка/подписи).
class StoryAuthor {
  const StoryAuthor({
    required this.id,
    this.name = '',
    this.username = '',
    this.avatarFile = '',
  });

  final String id;
  final String name;
  final String username;

  /// Имя файла аватара (пусто — инициалы).
  final String avatarFile;

  /// URL аватара или null (инициалы).
  String? get avatarUrl =>
      avatarFile.isEmpty ? null : userFileUrl(id, avatarFile);

  factory StoryAuthor.fromRecord(RecordModel user) => StoryAuthor(
    id: user.id,
    name: user.getStringValue('name'),
    username: user.getStringValue('username'),
    avatarFile: user.getStringValue('avatar'),
  );
}

/// Кружок сторис одного автора: аватар в баре + список сторис.
class StoryGroup {
  const StoryGroup({required this.author, required this.stories});

  final StoryAuthor author;
  final List<Story> stories;

  /// Свежайшая сторис (для сортировки баров).
  Story get latest => stories.last;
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
    this.failed = false,
    this.localPath = '',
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

  /// Не доставлено на сервер — показываем красный крестик (тап = повтор).
  final bool failed;

  /// Путь к локальному файлу голосового (у оптимистичной копии до отправки).
  final String localPath;

  /// Локальная оптимистичная копия (ещё не подтверждена сервером).
  bool get isLocal => id.startsWith('local-');

  bool get isVoice => voiceFile.isNotEmpty || localPath.isNotEmpty;

  Message copyWith({bool? failed, bool? read}) => Message(
    id: id,
    chatId: chatId,
    authorId: authorId,
    text: text,
    createdAt: createdAt,
    read: read ?? this.read,
    voiceFile: voiceFile,
    voiceSec: voiceSec,
    failed: failed ?? this.failed,
    localPath: localPath,
  );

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

/// Запись истории звонков (коллекция `calls` + expand caller/callee).
class CallHistoryEntry {
  const CallHistoryEntry({
    required this.id,
    required this.chatId,
    required this.callerId,
    required this.calleeId,
    required this.status,
    required this.createdAt,
    required this.updatedAt,
    required this.isOutgoing,
    required this.peerId,
    required this.peerName,
    required this.peerUsername,
    this.acceptedAt,
    this.peerAvatar = '',
  });

  final String id;
  final String chatId;
  final String callerId;
  final String calleeId;

  /// ringing | accepted | declined | ended.
  final String status;
  final DateTime createdAt;
  final DateTime updatedAt;
  final DateTime? acceptedAt;
  final bool isOutgoing;
  final String peerId;
  final String peerName;
  final String peerUsername;
  final String peerAvatar;

  static RecordModel? _expandUser(RecordModel record, String key) {
    final expand = record.data['expand'];
    if (expand is! Map) return null;
    final raw = expand[key];
    if (raw is! Map) return null;
    return RecordModel.fromJson(Map<String, dynamic>.from(raw));
  }

  factory CallHistoryEntry.fromRecord(RecordModel record, String myId) {
    final callerId = record.getStringValue('caller');
    final calleeId = record.getStringValue('callee');
    final outgoing = callerId == myId;
    final peer = _expandUser(record, outgoing ? 'callee' : 'caller');
    final peerId = outgoing ? calleeId : callerId;
    final username = peer?.getStringValue('username') ?? '';
    var name = peer?.getStringValue('name') ?? '';
    if (name.isEmpty) name = username;
    if (name.isEmpty) name = 'Пользователь';
    final acceptedRaw = record.getStringValue('accepted_at');
    return CallHistoryEntry(
      id: record.id,
      chatId: record.getStringValue('chat'),
      callerId: callerId,
      calleeId: calleeId,
      status: record.getStringValue('status'),
      createdAt: parseDate(record.getStringValue('created')),
      updatedAt: parseDate(record.getStringValue('updated')),
      acceptedAt: acceptedRaw.isEmpty ? null : parseDate(acceptedRaw),
      isOutgoing: outgoing,
      peerId: peerId,
      peerName: name,
      peerUsername: username,
      peerAvatar: peer?.getStringValue('avatar') ?? '',
    );
  }

  bool get isAnswered => acceptedAt != null || status == 'accepted';

  /// Входящий пропущенный (не принят).
  bool get isMissed =>
      !isOutgoing && status == 'ended' && acceptedAt == null;

  /// Исходящий, на который не ответили / который отменён до ответа.
  bool get isUnansweredOutgoing =>
      isOutgoing && status == 'ended' && acceptedAt == null;

  bool get isOngoing => status == 'ringing' || status == 'accepted';

  String get label {
    switch (status) {
      case 'ringing':
        return isOutgoing ? 'Исходящий вызов…' : 'Входящий вызов…';
      case 'accepted':
        return isOutgoing ? 'Исходящий' : 'Входящий';
      case 'declined':
        return 'Отклонён';
      case 'ended':
        if (isAnswered) return isOutgoing ? 'Исходящий' : 'Входящий';
        return isOutgoing ? 'Нет ответа' : 'Пропущенный';
      default:
        return status.isEmpty ? 'Звонок' : status;
    }
  }

  /// Длительность разговора (только для завершённого принятого вызова).
  Duration? get duration {
    if (!isAnswered || status != 'ended') return null;
    final started = acceptedAt;
    if (started == null) return null;
    final diff = updatedAt.difference(started);
    return diff.isNegative ? Duration.zero : diff;
  }
}

/// Формат даты для записи в PocketBase date-поле: `YYYY-MM-DD HH:MM:SS.mmmZ`.
String formatPbDate(DateTime value) {
  final utc = value.toUtc();
  String two(int n) => n.toString().padLeft(2, '0');
  String three(int n) => n.toString().padLeft(3, '0');
  return '${utc.year.toString().padLeft(4, '0')}-${two(utc.month)}-'
      '${two(utc.day)} ${two(utc.hour)}:${two(utc.minute)}:'
      '${two(utc.second)}.${three(utc.millisecond)}Z';
}

/// Парсит дату PocketBase (`2026-12-22 17:41:23.051Z`) в локальное время.
DateTime parseDate(String value) {
  if (value.isEmpty) {
    return DateTime.now();
  }
  return DateTime.parse(value).toLocal();
}

/// Валидация необязательного телефона: пусто — ок; иначе 10–15 цифр
/// (допускаются +, пробелы, скобки и дефисы).
String? validatePhone(String? value) {
  final s = (value ?? '').trim();
  if (s.isEmpty) return null;
  final digits = s.replaceAll(RegExp(r'[^0-9]'), '');
  if (digits.length < 10 || digits.length > 15) {
    return 'Телефон: 10–15 цифр';
  }
  if (!RegExp(r'^[0-9+()\-\s]+$').hasMatch(s)) {
    return 'Телефон: только цифры, +, пробелы, скобки и дефис';
  }
  return null;
}

/// Валидация названия чата: пусто — сброс к имени собеседника;
/// иначе не длиннее 64 символов (лимит поля `chats.name`).
String? validateChatName(String? value) {
  final s = (value ?? '').trim();
  if (s.length > 64) return 'Название чата — не длиннее 64 символов';
  return null;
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
