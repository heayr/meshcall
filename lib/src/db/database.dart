import 'package:drift/drift.dart';
import 'package:drift_flutter/drift_flutter.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../models.dart';

part 'database.g.dart';

/// Кэш списка чатов (офлайн-открытие приложения).
class CachedChats extends Table {
  TextColumn get id => text()();
  TextColumn get title => text()();

  /// Id участников через запятую (PocketBase id — алфавитно-цифровые).
  TextColumn get memberIds => text()();
  TextColumn get lastMessage => text()();
  TextColumn get lastSenderId => text()();
  DateTimeColumn get updatedAt => dateTime()();

  @override
  Set<Column> get primaryKey => {id};
}

/// Кэш сообщений (история чата офлайн).
class CachedMessages extends Table {
  TextColumn get id => text()();
  TextColumn get chatId => text()();
  TextColumn get authorId => text()();

  /// Колонка `text` занята методом Table, поэтому именуем иначе.
  TextColumn get messageText => text()();
  DateTimeColumn get createdAt => dateTime()();

  @override
  Set<Column> get primaryKey => {id};
}

@DriftDatabase(tables: [CachedChats, CachedMessages])
class AppDatabase extends _$AppDatabase {
  AppDatabase() : super(driftDatabase(name: 'meshcall'));

  @override
  int get schemaVersion => 1;

  // --- Чаты ---------------------------------------------------------------

  Future<List<Chat>> chats() async {
    final rows = await (select(cachedChats)
          ..orderBy([(t) => OrderingTerm.desc(t.updatedAt)]))
        .get();
    return [
      for (final r in rows)
        Chat(
          id: r.id,
          title: r.title,
          memberIds: r.memberIds.split(','),
          lastMessage: r.lastMessage,
          lastSenderId: r.lastSenderId,
          updatedAt: r.updatedAt,
        ),
    ];
  }

  Future<void> saveChats(List<Chat> chats) {
    return batch((b) {
      for (final c in chats) {
        final row = CachedChatsCompanion(
          id: Value(c.id),
          title: Value(c.title),
          memberIds: Value(c.memberIds.join(',')),
          lastMessage: Value(c.lastMessage),
          lastSenderId: Value(c.lastSenderId),
          updatedAt: Value(c.updatedAt.toUtc()),
        );
        b.insert(cachedChats, row, onConflict: DoUpdate((_) => row));
      }
    });
  }

  Future<void> deleteChat(String id) async {
    await (delete(cachedChats)..where((t) => t.id.equals(id))).go();
  }

  // --- Сообщения ----------------------------------------------------------

  Future<List<Message>> messagesForChat(String chatId) async {
    final rows = await (select(cachedMessages)
          ..where((t) => t.chatId.equals(chatId))
          ..orderBy([(t) => OrderingTerm.asc(t.createdAt)]))
        .get();
    return [
      for (final r in rows)
        Message(
          id: r.id,
          chatId: r.chatId,
          authorId: r.authorId,
          text: r.messageText,
          createdAt: r.createdAt,
        ),
    ];
  }

  Future<void> saveMessages(List<Message> messages) {
    return batch((b) {
      for (final m in messages) {
        final row = CachedMessagesCompanion(
          id: Value(m.id),
          chatId: Value(m.chatId),
          authorId: Value(m.authorId),
          messageText: Value(m.text),
          createdAt: Value(m.createdAt.toUtc()),
        );
        b.insert(cachedMessages, row, onConflict: DoUpdate((_) => row));
      }
    });
  }

  Future<void> deleteMessage(String id) async {
    await (delete(cachedMessages)..where((t) => t.id.equals(id))).go();
  }
}

/// Одна БД на всё приложение.
final appDatabaseProvider = Provider<AppDatabase>((ref) {
  final db = AppDatabase();
  ref.onDispose(db.close);
  return db;
});