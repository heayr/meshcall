import 'package:drift/drift.dart';
import 'package:drift_flutter/drift_flutter.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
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

  /// Прочитано ли сообщение собеседником (✓✓ в пузыре).
  BoolColumn get read => boolean().withDefault(const Constant(false))();

  /// Имя голосового файла (PB `voice`); DEFAULT '' — ALTER на живой таблице.
  TextColumn get voiceFile => text().withDefault(const Constant(''))();

  /// Длительность голосового в секундах; DEFAULT 0.
  IntColumn get voiceSec => integer().withDefault(const Constant(0))();

  /// Не доставлено на сервер — кэшируем, чтобы крестик пережил перезапуск.
  BoolColumn get failed => boolean().withDefault(const Constant(false))();

  /// Локальный файл голосового (нужен для повтора недоставленного).
  TextColumn get localPath => text().withDefault(const Constant(''))();

  @override
  Set<Column> get primaryKey => {id};
}

/// Кэш контактов (список офлайн).
class CachedContacts extends Table {
  TextColumn get id => text()();
  TextColumn get userId => text()();
  TextColumn get name => text()();

  /// Логин (username). В v7 колонка переименована из `email`.
  TextColumn get username => text()();

  /// Номер телефона контакта. DEFAULT '' — чтобы ALTER на уже
  /// существующей таблице не отказал на непустых строках.
  TextColumn get phone => text().withDefault(const Constant(''))();

  @override
  Set<Column> get primaryKey => {id};
}

@DriftDatabase(tables: [CachedChats, CachedMessages, CachedContacts])
class AppDatabase extends _$AppDatabase {
  AppDatabase() : super(_open());

  /// На web drift требует wasm-модули sqlite3 и worker (файлы лежат в `web/`).
  static DatabaseConnection _open() {
    if (kIsWeb) {
      return driftDatabase(
        name: 'meshcall',
        web: DriftWebOptions(
          sqlite3Wasm: Uri.parse('sqlite3.wasm'),
          driftWorker: Uri.parse('drift_worker.js'),
        ),
      );
    }
    return driftDatabase(name: 'meshcall');
  }

  @override
  int get schemaVersion => 8;

  /// v3: самовосстанавливающая миграция — гарантируем колонку `read`.
  ///
  /// Промежуточные dev-сборки уже проставили schemaVersion=2 без рабочей
  /// миграции (колонки `read` в таблице нет), поэтому простое `from < 2`
  /// на таких БД никогда не срабатывает. Проверяем фактическую схему через
  /// PRAGMA и добавляем колонку, только если её нет. Это чинит и v1-БД
  /// реальных пользователей, и «v2 без колонки» на телефоне.
  @override
  MigrationStrategy get migration => MigrationStrategy(
    onUpgrade: (m, from, to) async {
      await _ensureReadColumn(m);
      await _ensureContactsTable(m);
      await _ensurePhoneColumn(m);
      await _ensureVoiceColumns(m);
      await _ensureUsernameColumn(m);
      await _ensureFailedColumns(m);
    },
  );

  Future<void> _ensureReadColumn(Migrator m) async {
    try {
      final rows = await m.database
          .customSelect('PRAGMA table_info(cached_messages)')
          .get();
      final hasRead = rows.any((row) => row.data['name'] == 'read');
      if (hasRead) return;
    } catch (_) {
      // Если сама проверка не сработала — падаем ниже в ALTER:
      // ошибка «duplicate column» будет проглочена.
    }

    final t = cachedMessages;
    try {
      await m.addColumn(t, t.read);
    } catch (e) {
      // Колонка уже есть — это не ошибка.
      if (!e.toString().contains('duplicate column')) rethrow;
    }
  }

  /// v4: самовосстанавливающая миграция — гарантируем таблицу контактов.
  ///
  /// Промежуточные dev-сборки могли создать таблицу иначе, поэтому
  /// проверяем фактическую схему через sqlite_master и создаём, только
  /// если её нет (ошибка «table already exists» будет проглочена).
  Future<void> _ensureContactsTable(Migrator m) async {
    try {
      final rows = await m.database
          .customSelect(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='cached_contacts'",
          )
          .get();
      if (rows.isNotEmpty) return;
    } catch (_) {
      // Если сама проверка не сработала — падаем ниже в CREATE:
      // ошибка «table already exists» будет проглочена.
    }

    final t = cachedContacts;
    try {
      await m.createTable(t);
    } catch (e) {
      // Таблица уже есть — это не ошибка.
      if (!e.toString().contains('already exists')) rethrow;
    }
  }

  /// v5: самовосстанавливающая миграция — колонка `phone` в контактах.
  ///
  /// На БД, созданных до v5, колонки нет: добавляем через ALTER
  /// (DEFAULT '' — иначе SQLite отказал бы на непустой таблице).
  /// «duplicate column» проглатываем — колонка уже есть.
  Future<void> _ensurePhoneColumn(Migrator m) async {
    try {
      final rows = await m.database
          .customSelect('PRAGMA table_info(cached_contacts)')
          .get();
      final hasPhone = rows.any((row) => row.data['name'] == 'phone');
      if (hasPhone) return;
    } catch (_) {
      // Проверка не сработала — падаем ниже в ALTER.
    }

    final t = cachedContacts;
    try {
      await m.addColumn(t, t.phone);
    } catch (e) {
      if (!e.toString().contains('duplicate column')) rethrow;
    }
  }

  /// v6: самовосстанавливающая миграция — колонки `voice_file`/`voice_sec`
  /// в кэше сообщений (голосовые сообщения).
  ///
  /// Проверяем фактическую схему через PRAGMA; «duplicate column»
  /// проглатываем — колонка уже есть.
  Future<void> _ensureVoiceColumns(Migrator m) async {
    final t = cachedMessages;
    Set<String> existing = {};
    try {
      final rows = await m.database
          .customSelect('PRAGMA table_info(cached_messages)')
          .get();
      existing = {for (final row in rows) row.data['name'] as String};
    } catch (_) {
      // Проверка не сработала — падаем ниже в ALTER.
    }

    if (!existing.contains('voiceFile')) {
      try {
        await m.addColumn(t, t.voiceFile);
      } catch (e) {
        if (!e.toString().contains('duplicate column')) rethrow;
      }
    }
    if (!existing.contains('voiceSec')) {
      try {
        await m.addColumn(t, t.voiceSec);
      } catch (e) {
        if (!e.toString().contains('duplicate column')) rethrow;
      }
    }
  }

  /// v7: самовосстанавливающая миграция — колонка `email` контактов
  /// переименовывается в `username` (вход по логину вместо email).
  ///
  /// Если есть колонка `email` — переименовываем; если нет ни той, ни
  /// другой — добавляем. «duplicate column» проглатываем.
  Future<void> _ensureUsernameColumn(Migrator m) async {
    try {
      final rows = await m.database
          .customSelect('PRAGMA table_info(cached_contacts)')
          .get();
      final names = {for (final row in rows) row.data['name'] as String};
      if (names.contains('username')) return;
      if (names.contains('email')) {
        await m.database.customStatement(
          'ALTER TABLE cached_contacts RENAME COLUMN email TO username',
        );
        return;
      }
    } catch (_) {
      // Проверка не сработала — падаем ниже в ALTER.
    }

    try {
      await m.addColumn(cachedContacts, cachedContacts.username);
    } catch (e) {
      if (!e.toString().contains('duplicate column')) rethrow;
    }
  }

  /// v8: самовосстанавливающая миграция — колонки `failed`/`localPath`
  /// в кэше сообщений (недоставленные сообщения переживают перезапуск).
  Future<void> _ensureFailedColumns(Migrator m) async {
    final t = cachedMessages;
    Set<String> existing = {};
    try {
      final rows = await m.database
          .customSelect('PRAGMA table_info(cached_messages)')
          .get();
      existing = {for (final row in rows) row.data['name'] as String};
    } catch (_) {
      // Если проверка не сработала — падаем ниже в ALTER:
      // ошибка «duplicate column» будет проглочена.
    }

    if (!existing.contains('failed')) {
      try {
        await m.addColumn(t, t.failed);
      } catch (e) {
        if (!e.toString().contains('duplicate column')) rethrow;
      }
    }
    if (!existing.contains('localPath')) {
      try {
        await m.addColumn(t, t.localPath);
      } catch (e) {
        if (!e.toString().contains('duplicate column')) rethrow;
      }
    }
  }

  // --- Чаты ---------------------------------------------------------------

  Future<List<Chat>> chats() async {
    final rows = await (select(
      cachedChats,
    )..orderBy([(t) => OrderingTerm.desc(t.updatedAt)])).get();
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
    final rows =
        await (select(cachedMessages)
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
          read: r.read,
          voiceFile: r.voiceFile,
          voiceSec: r.voiceSec,
          failed: r.failed,
          localPath: r.localPath,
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
          read: Value(m.read),
          voiceFile: Value(m.voiceFile),
          voiceSec: Value(m.voiceSec),
          failed: Value(m.failed),
          localPath: Value(m.localPath),
        );
        b.insert(cachedMessages, row, onConflict: DoUpdate((_) => row));
      }
    });
  }

  Future<void> deleteMessage(String id) async {
    await (delete(cachedMessages)..where((t) => t.id.equals(id))).go();
  }

  /// Убрать кэш всех сообщений чата (выход из чата / удаление чата).
  Future<void> deleteMessagesForChat(String chatId) async {
    await (delete(cachedMessages)..where((t) => t.chatId.equals(chatId))).go();
  }

  // --- Контакты ----------------------------------------------------------

  Future<List<Contact>> contacts() async {
    final rows = await (select(
      cachedContacts,
    )..orderBy([(t) => OrderingTerm.asc(t.name)])).get();
    return [
      for (final r in rows)
        Contact(
          id: r.id,
          userId: r.userId,
          name: r.name,
          username: r.username,
          phone: r.phone,
        ),
    ];
  }

  Future<void> saveContacts(List<Contact> contacts) {
    return batch((b) {
      for (final c in contacts) {
        final row = CachedContactsCompanion(
          id: Value(c.id),
          userId: Value(c.userId),
          name: Value(c.name),
          username: Value(c.username),
          phone: Value(c.phone),
        );
        b.insert(cachedContacts, row, onConflict: DoUpdate((_) => row));
      }
    });
  }

  Future<void> deleteContact(String id) async {
    await (delete(cachedContacts)..where((t) => t.id.equals(id))).go();
  }

  /// Полная очистка локального кэша (вызывается при выходе из аккаунта,
  /// чтобы данные предыдущего пользователя не остались на устройстве).
  Future<void> clearAll() {
    return batch((b) {
      b.deleteAll(cachedChats);
      b.deleteAll(cachedMessages);
      b.deleteAll(cachedContacts);
    });
  }
}

/// Одна БД на всё приложение.
final appDatabaseProvider = Provider<AppDatabase>((ref) {
  final db = AppDatabase();
  ref.onDispose(db.close);
  return db;
});
