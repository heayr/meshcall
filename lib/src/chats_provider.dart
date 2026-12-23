import 'dart:async';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:http/http.dart' as http;
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'db/database.dart';
import 'models.dart';

/// Список чатов текущего пользователя.
/// Realtime: подписка на `chats/*` (сервер фильтрует по ListRule —
/// приходят только события чатов, где пользователь состоит).
final chatsProvider = AsyncNotifierProvider<ChatsNotifier, List<Chat>>(
  ChatsNotifier.new,
);

class ChatsNotifier extends AsyncNotifier<List<Chat>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);
  AppDatabase get _db => ref.read(appDatabaseProvider);

  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<Chat>> build() async {
    // Перестраиваемся при смене auth-статуса (вход/выход/одобрение).
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <Chat>[];
    }

    // Кэш показываем сразу — быстрый холодный старт и офлайн-режим.
    final cached = await _db.chats();
    if (cached.isNotEmpty) {
      state = AsyncData(cached);
    }

    final myId = _pb.authStore.record?.id ?? '';
    List<Chat> chats;
    try {
      final records = await _pb
          .collection('chats')
          .getFullList(expand: 'members', sort: '-updated');
      chats = [for (final r in records) Chat.fromRecord(r, myId)]
        ..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
      await _db.saveChats(chats);
    } catch (_) {
      // Офлайн: отдаём кэш, если он есть; иначе ошибка.
      if (cached.isNotEmpty) return cached;
      rethrow;
    }

    await _subscribe(myId);
    return chats;
  }

  Future<void> _subscribe(String myId) async {
    try {
      _unsubscribe = await _pb
          .collection('chats')
          .subscribe('*', (e) => _onEvent(e, myId), expand: 'members');
      ref.onDispose(() => _unsubscribe?.call());
    } catch (_) {
      // Реалтайм недоступен — список работает, обновится при пересборке.
    }
  }

  void _onEvent(RecordSubscriptionEvent e, String myId) {
    final record = e.record;
    if (record == null) return;
    final current = state.value;
    if (current == null) return;

    final incoming = Chat.fromRecord(record, myId);
    final next = [...current];
    switch (e.action) {
      case 'delete':
        next.removeWhere((c) => c.id == incoming.id);
      case 'create':
      case 'update':
        final i = next.indexWhere((c) => c.id == incoming.id);
        if (i < 0) {
          next.add(incoming);
        } else if (incoming.memberIds.isEmpty) {
          // Событие без expand.members — сохраняем имя/участников,
          // обновляем только превью и время.
          next[i] = current[i].copyWith(
            lastMessage: incoming.lastMessage,
            lastSenderId: incoming.lastSenderId,
            updatedAt: incoming.updatedAt,
          );
        } else {
          next[i] = incoming;
        }
    }
    next.sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    state = AsyncData(next);

    // Кэш: сохраняем изменение fire-and-forget.
    if (e.action == 'delete') {
      _db.deleteChat(incoming.id);
    } else {
      final i = current.indexWhere((c) => c.id == incoming.id);
      // Событие без expand.members — кэш храним с уже известными данными.
      final toSave = incoming.memberIds.isEmpty && i >= 0 ? next[i] : incoming;
      _db.saveChats([toSave]);
    }
  }

  /// Открыть (или создать) 1-на-1 чат с пользователем; возвращает id чата.
  ///
  /// Использование: FAB «Новый чат» и тап по контакту. Новый чат
  /// приходит в список своим realtime-событием `chats/*`.
  Future<String> openChatWith(UserOption user) async {
    final myId = _pb.authStore.record?.id ?? '';
    final chats = state.value ?? const <Chat>[];
    for (final chat in chats) {
      if (chat.memberIds.contains(user.id)) {
        return chat.id;
      }
    }

    // Правило create: members.id ?= @request.auth.id.
    final record = await _pb
        .collection('chats')
        .create(
          body: {
            'members': [myId, user.id],
          },
        );

    // Кэш пишем сразу — чат виден до realtime-события.
    final chat = Chat(
      id: record.id,
      title: user.name,
      memberIds: [myId, user.id],
      lastMessage: '',
      lastSenderId: '',
      updatedAt: DateTime.now(),
    );
    _db.saveChats([chat]);
    return chat.id;
  }
}

/// Состояние сообщений чата: список (старые → новые) + пагинация.
class MessagesState {
  const MessagesState({
    required this.messages,
    this.hasMore = false,
    this.loadingMore = false,
  });

  final List<Message> messages;

  /// На сервере есть ещё более старые сообщения.
  final bool hasMore;
  final bool loadingMore;
}

/// Формат даты PocketBase для фильтра: `YYYY-MM-DD HH:MM:SS.mmmZ`.
String _pbTimestamp(DateTime utc) {
  String two(int n) => n.toString().padLeft(2, '0');
  String three(int n) => n.toString().padLeft(3, '0');
  return '${utc.year.toString().padLeft(4, '0')}-${two(utc.month)}-'
      '${two(utc.day)} ${two(utc.hour)}:${two(utc.minute)}:'
      '${two(utc.second)}.${three(utc.millisecond)}Z';
}

/// Сообщения одного чата (autoDispose: живёт, пока открыт экран чата).
/// Загружаются страницами по [_pageSize] (сначала последние), старые —
/// по прокрутке вверх (`loadMore`).
final messagesProvider = AsyncNotifierProvider.autoDispose
    .family<MessagesNotifier, MessagesState, String>(
      (chatId) => MessagesNotifier(chatId),
    );

class MessagesNotifier extends AsyncNotifier<MessagesState> {
  MessagesNotifier(this.chatId);

  final String chatId;
  static const int _pageSize = 50;

  PocketBase get _pb => ref.read(pocketBaseProvider);
  AppDatabase get _db => ref.read(appDatabaseProvider);

  UnsubscribeFunc? _unsubscribe;

  @override
  Future<MessagesState> build() async {
    // Кэш показываем сразу — история чата видна до ответа сервера
    // (последняя страница, чтобы не грузить весь кэш в список).
    final cachedAll = await _db.messagesForChat(chatId);
    final cached = cachedAll.length > _pageSize
        ? cachedAll.sublist(cachedAll.length - _pageSize)
        : cachedAll;
    if (cached.isNotEmpty) {
      state = AsyncData(
        MessagesState(messages: cached, hasMore: cachedAll.length > _pageSize),
      );
    }

    List<Message> messages;
    bool hasMore;
    try {
      final page = await _pb
          .collection('messages')
          .getList(
            page: 1,
            perPage: _pageSize,
            filter: 'chat="$chatId"',
            sort: '-created',
          );
      messages = [for (final r in page.items) Message.fromRecord(r)]
        ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
      hasMore = page.page < page.totalPages;
      await _db.saveMessages(messages);
      // Открыли чат — входящие помечаем прочитанными.
      markRead();
    } catch (_) {
      // Офлайн: отдаём кэш, если он есть; иначе ошибка.
      if (cached.isNotEmpty) {
        return MessagesState(
          messages: cached,
          hasMore: cachedAll.length > _pageSize,
        );
      }
      rethrow;
    }

    await _subscribe();
    return MessagesState(messages: messages, hasMore: hasMore);
  }

  /// Догрузка предыдущей страницы (более старых сообщений) при прокрутке.
  Future<void> loadMore() async {
    final current = state.value;
    if (current == null ||
        !current.hasMore ||
        current.loadingMore ||
        current.messages.isEmpty) {
      return;
    }
    state = AsyncData(
      MessagesState(
        messages: current.messages,
        hasMore: current.hasMore,
        loadingMore: true,
      ),
    );
    try {
      final oldest = current.messages.first.createdAt.toUtc();
      final page = await _pb
          .collection('messages')
          .getList(
            page: 1,
            perPage: _pageSize,
            filter: 'chat="$chatId" && created < "${_pbTimestamp(oldest)}"',
            sort: '-created',
          );
      final older = [for (final r in page.items) Message.fromRecord(r)]
        ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
      final known = {for (final m in current.messages) m.id};
      final merged = [
        ...older.where((m) => !known.contains(m.id)),
        ...current.messages,
      ];
      if (older.isNotEmpty) await _db.saveMessages(older);
      state = AsyncData(
        MessagesState(
          messages: merged,
          hasMore: page.page < page.totalPages,
        ),
      );
    } catch (_) {
      // Ошибка сети — оставляем уже загруженное, можно повторить позже.
      state = AsyncData(
        MessagesState(
          messages: current.messages,
          hasMore: current.hasMore,
        ),
      );
    }
  }

  /// Обновить список сообщений, сохранив флаги пагинации.
  void _setMessages(List<Message> next) {
    final s = state.value;
    state = AsyncData(
      MessagesState(
        messages: next,
        hasMore: s?.hasMore ?? false,
        loadingMore: false,
      ),
    );
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe = await _pb
          .collection('messages')
          .subscribe('*', _onEvent, filter: 'chat="$chatId"');
      ref.onDispose(() => _unsubscribe?.call());
    } catch (_) {
      // Реалтайм недоступен — список работает, обновится при reopen.
    }
  }

  void _onEvent(RecordSubscriptionEvent e) {
    final record = e.record;
    if (record == null) return;
    if (record.getStringValue('chat') != chatId) return;
    final current = state.value;
    if (current == null) return;

    final message = Message.fromRecord(record);
    final next = [...current.messages];
    switch (e.action) {
      case 'delete':
        next.removeWhere((m) => m.id == message.id);
      case 'create':
        // Входящее сообщение при открытом чате — сразу прочитано.
        if (message.authorId != (_pb.authStore.record?.id ?? '')) {
          markRead(messageId: message.id);
        }
        if (!next.any((m) => m.id == message.id)) next.add(message);
      case 'update':
        final i = next.indexWhere((m) => m.id == message.id);
        if (i >= 0) {
          next[i] = message;
        } else {
          next.add(message);
        }
    }
    next.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    _setMessages(next);

    // Кэш: сохраняем изменение fire-and-forget.
    if (e.action == 'delete') {
      _db.deleteMessage(message.id);
    } else {
      _db.saveMessages([message]);
    }
  }

  /// Отправка: сразу добавляем сообщение в список (оптимистично),
  /// realtime-событие затем заменит запись по id.
  /// Превью чата обновляется best-effort (список чатов отразит его
  /// своим realtime-событием `chats/*`).
  Future<void> send(String text) async {
    final record = await _pb
        .collection('messages')
        .create(
          body: {
            'chat': chatId,
            // Правило create требует author = @request.auth.id.
            'author': _pb.authStore.record?.id ?? '',
            'text': text,
          },
        );
    final message = Message.fromRecord(record);

    // Кэш: сразу сохраняем отправленное сообщение.
    _db.saveMessages([message]);

    final current = state.value?.messages ?? const <Message>[];
    final next = [...current];
    final i = next.indexWhere((m) => m.id == message.id);
    if (i >= 0) {
      next[i] = message;
    } else {
      next.add(message);
    }
    next.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    _setMessages(next);

    try {
      await _pb
          .collection('chats')
          .update(
            chatId,
            body: {
              'last_message': text,
              'last_sender': _pb.authStore.record?.id ?? '',
              'last_message_at': DateTime.now().toUtc().toIso8601String(),
            },
          );
    } catch (_) {
      // Превью некритично: подтянется событием или при следующем входе.
    }
  }

  /// Отправка голосового сообщения: файл `voice` + длительность `voice_sec`.
  ///
  /// [filePath] — временный файл записи (.m4a); после успешной загрузки
  /// удаляется (копия уже на сервере). Превью чата — «Голосовое сообщение».
  Future<void> sendVoice({
    required String filePath,
    required int seconds,
  }) async {
    final bytes = await File(filePath).readAsBytes();
    final cut = filePath.lastIndexOf(Platform.pathSeparator);
    final name = cut >= 0 ? filePath.substring(cut + 1) : filePath;

    final record = await _pb
        .collection('messages')
        .create(
          body: {
            'chat': chatId,
            // Правило create требует author = @request.auth.id.
            'author': _pb.authStore.record?.id ?? '',
            'voice_sec': seconds,
          },
          files: [http.MultipartFile.fromBytes('voice', bytes, filename: name)],
        );
    final message = Message.fromRecord(record);

    // Кэш: сразу сохраняем отправленное сообщение.
    _db.saveMessages([message]);

    final current = state.value?.messages ?? const <Message>[];
    final next = [...current];
    final i = next.indexWhere((m) => m.id == message.id);
    if (i >= 0) {
      next[i] = message;
    } else {
      next.add(message);
    }
    next.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    _setMessages(next);

    // Временный файл больше не нужен.
    try {
      await File(filePath).delete();
    } catch (_) {
      // Некритично.
    }

    try {
      await _pb
          .collection('chats')
          .update(
            chatId,
            body: {
              'last_message': 'Голосовое сообщение',
              'last_sender': _pb.authStore.record?.id ?? '',
              'last_message_at': DateTime.now().toUtc().toIso8601String(),
            },
          );
    } catch (_) {
      // Превью некритично: подтянется событием или при следующем входе.
    }
  }

  /// Отметить прочитанным: конкретное сообщение (`messageId`) или все
  /// входящие непрочитанные в чате (при открытии экрана). Ошибка
  /// некритична — повторится при следующем открытии чата.
  void markRead({String? messageId}) {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return;
    unawaited(_markReadRun(myId, messageId));
  }

  Future<void> _markReadRun(String myId, String? messageId) async {
    try {
      if (messageId != null) {
        await _pb
            .collection('messages')
            .update(messageId, body: {'read': true});
        return;
      }
      final records = await _pb
          .collection('messages')
          .getFullList(
            filter: 'chat="$chatId" && read=false && author!="$myId"',
          );
      for (final r in records) {
        await _pb.collection('messages').update(r.id, body: {'read': true});
      }
    } catch (_) {
      // Некритично: прочитается при следующем открытии чата.
    }
  }
}
