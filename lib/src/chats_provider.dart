import 'dart:async';
import 'dart:io' show File, Platform;
import 'dart:typed_data';

import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/widgets.dart';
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

class ChatsNotifier extends AsyncNotifier<List<Chat>>
    with WidgetsBindingObserver {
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

    // Возврат из фона — догружаем чаты, пропущенные пока приложение спало.
    WidgetsBinding.instance.addObserver(this);
    ref.onDispose(() => WidgetsBinding.instance.removeObserver(this));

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

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) unawaited(refresh());
  }

  /// Перечитать список чатов с сервера (без экрана загрузки).
  Future<void> refresh() async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return;
    try {
      final records = await _pb
          .collection('chats')
          .getFullList(expand: 'members', sort: '-updated');
      final chats = [for (final r in records) Chat.fromRecord(r, myId)]
        ..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
      await _db.saveChats(chats);
      state = AsyncData(chats);
    } catch (_) {
      // Офлайн — остаёмся на текущем списке (кэш уже показан).
    }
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
        if (incoming.memberIds.isNotEmpty &&
            !incoming.memberIds.contains(myId)) {
          // Меня исключили из участников (или я сам вышел) — чат убираем.
          next.removeWhere((c) => c.id == incoming.id);
        } else {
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
    }
    next.sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    state = AsyncData(next);

    // Кэш: сохраняем изменение fire-and-forget.
    final stillMine = next.any((c) => c.id == incoming.id);
    if (e.action == 'delete' || !stillMine) {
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
      // Только личный чат 1-на-1: группа с этим человеком — не он.
      if (!chat.isGroup &&
          chat.memberIds.length == 2 &&
          chat.memberIds.contains(user.id)) {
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

  /// Создать групповой чат (создатель — владелец `owner`).
  /// [memberIds] может быть пустым: участников можно добавить позже
  /// кнопкой «Пригласить» в чате. Возвращает id созданного чата.
  Future<String> createGroup({
    required String name,
    List<String> memberIds = const [],
  }) async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) throw StateError('Нет авторизации');
    final members = <String>[myId];
    for (final id in memberIds) {
      if (id.isNotEmpty && id != myId && !members.contains(id)) {
        members.add(id);
      }
    }
    if (members.length > 250) {
      throw StateError('Слишком много участников');
    }
    final title = name.trim();
    // Правило create: members.id ?= auth, owner = auth.
    final record = await _pb
        .collection('chats')
        .create(
          body: {
            'name': title,
            'owner': myId,
            'members': members,
          },
        );
    String otherId = '';
    for (final id in members) {
      if (id != myId) {
        otherId = id;
        break;
      }
    }
    final chat = Chat(
      id: record.id,
      title: title,
      name: title,
      ownerId: myId,
      memberIds: members,
      otherId: otherId,
      lastMessage: '',
      lastSenderId: '',
      updatedAt: DateTime.now(),
    );
    if (state.value == null) {
      state = AsyncData([chat]);
      await _db.saveChats([chat]);
    } else {
      await _upsertChat(chat);
    }
    return chat.id;
  }

  /// Добавить пользователей в существующий чат (основатель или пользователь
  /// с `can_invite`; серверная updateRule это проверяет). 1-на-1 чат становится
  /// групповым. Возвращает true при успехе.
  Future<bool> addMembers(String chatId, List<String> ids) async {
    if (ids.isEmpty) return false;
    final chats = state.value ?? const <Chat>[];
    Chat? chat;
    for (final c in chats) {
      if (c.id == chatId) {
        chat = c;
        break;
      }
    }
    if (chat == null) return false;

    // Лимит 250 участников (maxSelect на сервере).
    final merged = {...chat.memberIds}..addAll(ids);
    if (merged.length > 250) return false;

    try {
      // Правило update: members менять может основатель/can_invite-участник.
      await _pb
          .collection('chats')
          .update(chatId, body: {'members': merged.toList()});
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Переименовать чат (поле `name`). Пустое имя — сброс к имени
  /// собеседника. Меняется только `name`, поэтому правило update пускает
  /// любого участника. Возвращает true при успехе.
  Future<bool> renameChat(String chatId, String name) async {
    final title = name.trim();
    if (validateChatName(title) != null) return false;
    try {
      await _pb.collection('chats').update(chatId, body: {'name': title});
      await _reloadChat(chatId);
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Перечитать один чат (с expand.members) и обновить список и кэш.
  Future<void> _reloadChat(String chatId) async {
    final myId = _pb.authStore.record?.id ?? '';
    try {
      final r = await _pb.collection('chats').getOne(chatId, expand: 'members');
      final updated = Chat.fromRecord(r, myId);
      await _upsertChat(updated);
    } catch (_) {
      // Не критично: realtime-событие всё равно обновит список.
    }
  }

  Future<void> _upsertChat(Chat updated) async {
    final current = state.value ?? const <Chat>[];
    final next = [
      for (final c in current)
        if (c.id == updated.id) updated else c,
    ]..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    state = AsyncData(next);
    await _db.saveChats([updated]);
  }

  /// Покинуть групповой чат: убрать себя из участников. Правило update
  /// на сервере разрешает участнику убрать только себя.
  Future<bool> leaveChat(String chatId) async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return false;
    final chats = state.value ?? const <Chat>[];
    Chat? chat;
    for (final c in chats) {
      if (c.id == chatId) {
        chat = c;
        break;
      }
    }
    if (chat == null || !chat.memberIds.contains(myId)) return false;
    final left = [
      for (final id in chat.memberIds)
        if (id != myId) id,
    ];
    if (left.isEmpty) return false;
    try {
      await _pb.collection('chats').update(chatId, body: {'members': left});
      await _forgetChat(chatId);
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Удалить чат у всех участников (правило delete: любой участник).
  Future<bool> deleteChat(String chatId) async {
    try {
      await _pb.collection('chats').delete(chatId);
      await _forgetChat(chatId);
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Убрать чат из списка и локального кэша (выход/удаление/исключение).
  Future<void> _forgetChat(String chatId) async {
    final current = state.value ?? const <Chat>[];
    state = AsyncData([
      for (final c in current)
        if (c.id != chatId) c,
    ]);
    await _db.deleteChat(chatId);
    await _db.deleteMessagesForChat(chatId);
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

class MessagesNotifier extends AsyncNotifier<MessagesState>
    with WidgetsBindingObserver {
  MessagesNotifier(this.chatId);

  final String chatId;
  static const int _pageSize = 50;

  /// Сколько ждём сервер при отправке; по истечении — крестик недоставки.
  static const Duration _sendTimeout = Duration(seconds: 20);

  /// Id сообщений, которые сейчас отправляются/повторяются (защита от
  /// повторного тапа по крестику и дублей).
  final Set<String> _delivering = {};

  /// Периодический повтор, пока в чате есть недоставленные сообщения.
  Timer? _retryTimer;

  PocketBase get _pb => ref.read(pocketBaseProvider);
  AppDatabase get _db => ref.read(appDatabaseProvider);

  UnsubscribeFunc? _unsubscribe;

  /// Монитор связи: при возврате онлайна — авто-повтор недоставленных.
  StreamSubscription<List<ConnectivityResult>>? _connectivitySub;

  @override
  Future<MessagesState> build() async {
    // Возврат из фона — догружаем сообщения, пришедшие пока спали.
    WidgetsBinding.instance.addObserver(this);
    ref.onDispose(() => WidgetsBinding.instance.removeObserver(this));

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

    // К кэшу прилипают локальные недоставленные сообщения (крестик
    // переживает перезапуск): серверный список их не содержит.
    final serverIds = {for (final m in messages) m.id};
    final locals = cachedAll.where(
      (m) => m.isLocal && !serverIds.contains(m.id),
    );
    final merged = [...messages, ...locals]
      ..sort((a, b) => a.createdAt.compareTo(b.createdAt));

    // Кэш с недоставленными сообщениями (крестики переживают перезапуск):
    // на открытии чата запускаем периодический повтор, чтобы сообщения
    // ушли сами, как только сеть готова.
    if (merged.any((m) => m.failed && m.isLocal)) _ensureRetryTimer();

    await _subscribe();
    await _watchConnectivity();
    return MessagesState(messages: merged, hasMore: hasMore);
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
        MessagesState(messages: merged, hasMore: page.page < page.totalPages),
      );
    } catch (_) {
      // Ошибка сети — оставляем уже загруженное, можно повторить позже.
      state = AsyncData(
        MessagesState(messages: current.messages, hasMore: current.hasMore),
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

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_resync());
      unawaited(_retryFailed());
    }
  }

  /// Слушаем связь: вернулась онлайн — автоматически повторяем все
  /// недоставленные сообщения этого чата (крестик остаётся, если снова
  /// не вышло).
  Future<void> _watchConnectivity() async {
    try {
      _connectivitySub = Connectivity().onConnectivityChanged.listen((results) {
        final online = results.any((r) => r != ConnectivityResult.none);
        if (online) unawaited(_retryFailed());
      });
      ref.onDispose(() => _connectivitySub?.cancel());
    } catch (_) {
      // Монитор недоступен — работает ручной повтор по тапу.
    }
    ref.onDispose(() {
      _retryTimer?.cancel();
      _retryTimer = null;
    });
  }

  /// Повторить все недоставленные сообщения чата (связь вернулась /
  /// приложение resumed). Последовательно, через [_delivering] — без дублей.
  Future<void> _retryFailed() async {
    final current = state.value;
    if (current == null) return;
    final failed = current.messages
        .where((m) => m.failed && m.isLocal && !_delivering.contains(m.id))
        .toList();
    for (final m in failed) {
      await retry(m);
    }
    // Событие связи может прийти раньше, чем сеть реально готова (handshake
    // ещё рвётся) — тогда попытка падает. Пока недоставленные остались,
    // повторяем периодически; когда всё ушло — глушим таймер.
    final left = (state.value?.messages ?? const <Message>[])
        .where((m) => m.failed && m.isLocal)
        .length;
    if (left == 0) {
      _retryTimer?.cancel();
      _retryTimer = null;
    } else {
      _ensureRetryTimer();
    }
  }

  /// Запустить периодический повтор (10 с), пока есть недоставленные.
  void _ensureRetryTimer() {
    _retryTimer ??= Timer.periodic(
      const Duration(seconds: 10),
      (_) => unawaited(_retryFailed()),
    );
  }

  /// Вернулись из фона: забираем последнюю страницу с сервера и сливаем с
  /// текущим списком (не теряя локальные/недоставленные сообщения).
  Future<void> _resync() async {
    final current = state.value;
    if (current == null) return;
    try {
      final page = await _pb
          .collection('messages')
          .getList(
            page: 1,
            perPage: _pageSize,
            filter: 'chat="$chatId"',
            sort: '-created',
          );
      final fetched = [for (final r in page.items) Message.fromRecord(r)];
      final byId = {for (final m in current.messages) m.id: m};
      for (final m in fetched) {
        byId[m.id] = m;
      }
      final merged = byId.values.toList()
        ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
      await _db.saveMessages(fetched);
      _setMessages(merged);
      // Открытый чат — входящие сразу прочитаны.
      markRead();
    } catch (_) {
      // Офлайн — остаёмся на текущем списке.
    }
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
        } else {
          // Эхо своего сообщения: убираем локальную копию (если она ещё в
          // списке), чтобы не было дубля. Кэш локальной копии тоже чистим.
          final locals = next
              .where(
                (m) =>
                    m.isLocal &&
                    m.text == message.text &&
                    m.voiceSec == message.voiceSec,
              )
              .toList();
          next.removeWhere((m) => locals.contains(m));
          for (final m in locals) {
            _db.deleteMessage(m.id);
          }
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

  // --- Отправка: оптимистично, с индикатором недоставки ---------------------

  String _newLocalId() => 'local-${DateTime.now().microsecondsSinceEpoch}';

  void _addLocal(Message message) {
    final current = state.value?.messages ?? const <Message>[];
    final next = [...current, message]
      ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
    _setMessages(next);
  }

  /// Заменить локальную копию подтверждённым серверным сообщением.
  void _replaceLocal(String localId, Message server) {
    final current = state.value?.messages ?? const <Message>[];
    final next = [
      for (final m in current)
        if (m.id != localId && m.id != server.id) m,
      server,
    ]..sort((a, b) => a.createdAt.compareTo(b.createdAt));
    _setMessages(next);
    // Локальная копия больше не нужна: серверное сообщение уже в кэше.
    _db.deleteMessage(localId);
  }

  void _updateLocal(String id, Message Function(Message) update) {
    final current = state.value?.messages ?? const <Message>[];
    _setMessages([
      for (final m in current)
        if (m.id == id) update(m) else m,
    ]);
  }

  /// Отправка: сразу добавляем сообщение в список (оптимистично).
  /// При ошибке помечаем `failed` — в пузыре красный крестик (тап = повтор).
  Future<void> send(String text) async {
    final myId = _pb.authStore.record?.id ?? '';
    final local = Message(
      id: _newLocalId(),
      chatId: chatId,
      authorId: myId,
      text: text,
      createdAt: DateTime.now(),
    );
    _addLocal(local);
    await _deliverText(local);
  }

  /// Пометить локальное сообщение недоставленным и сохранить в кэш
  /// (крестик переживёт перезапуск приложения).
  void _markFailed(Message local) {
    _updateLocal(local.id, (m) => m.copyWith(failed: true));
    _db.saveMessages([local.copyWith(failed: true)]);
    _ensureRetryTimer();
  }

  Future<void> _deliverText(Message local) async {
    try {
      final record = await _pb
          .collection('messages')
          .create(
            body: {
              'chat': chatId,
              // Правило create требует author = @request.auth.id.
              'author': _pb.authStore.record?.id ?? '',
              'text': local.text,
            },
          )
          .timeout(_sendTimeout);
      final message = Message.fromRecord(record);
      _db.saveMessages([message]);
      _replaceLocal(local.id, message);
      await _touchChatPreview(local.text);
    } catch (_) {
      _markFailed(local);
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
    final myId = _pb.authStore.record?.id ?? '';
    final local = Message(
      id: _newLocalId(),
      chatId: chatId,
      authorId: myId,
      text: '',
      createdAt: DateTime.now(),
      voiceSec: seconds,
      localPath: filePath,
    );
    _addLocal(local);
    await _deliverVoice(local);
  }

  Future<void> _deliverVoice(Message local) async {
    final path = local.localPath;
    try {
      // Web: localPath — blob URL (record_web отдаёт его из stop()), читаем
      // через http. Native: обычный файл на диске.
      final Uint8List bytes;
      final String name;
      if (kIsWeb) {
        bytes = await _readBlobUrl(path);
        name = 'voice_${local.voiceSec}s.m4a';
      } else {
        bytes = await File(path).readAsBytes();
        final cut = path.lastIndexOf(Platform.pathSeparator);
        name = cut >= 0 ? path.substring(cut + 1) : path;
      }
      final record = await _pb
          .collection('messages')
          .create(
            body: {
              'chat': chatId,
              // Правило create требует author = @request.auth.id.
              'author': _pb.authStore.record?.id ?? '',
              'voice_sec': local.voiceSec,
            },
            files: [
              http.MultipartFile.fromBytes('voice', bytes, filename: name),
            ],
          )
          .timeout(_sendTimeout);
      final message = Message.fromRecord(record);
      _db.saveMessages([message]);
      _replaceLocal(local.id, message);

      // Временный файл больше не нужен (на web — blob URL, удалять нечего).
      if (!kIsWeb) {
        try {
          await File(path).delete();
        } catch (_) {
          // Некритично.
        }
      }
      await _touchChatPreview('Голосовое сообщение');
    } catch (_) {
      // Файл оставляем (localPath в кэше) — понадобится для повтора.
      _markFailed(local);
    }
  }

  /// Прочитать blob URL (web) в байты. На web record_web отдаёт из stop()
  /// blob: URL — File(path) его не читает, нужен http.get.
  static Future<Uint8List> _readBlobUrl(String url) async {
    final resp = await http.get(Uri.parse(url));
    if (resp.statusCode != 200) {
      throw StateError('blob: HTTP ${resp.statusCode}');
    }
    return resp.bodyBytes;
  }

  /// Повторить отправку недоставленного сообщения (тап по крестику).
  /// Пока идёт попытка — повторные тапы игнорируются (без дублей).
  Future<void> retry(Message message) async {
    if (!message.failed || !message.isLocal) return;
    if (_delivering.contains(message.id)) return;
    _delivering.add(message.id);
    try {
      _updateLocal(message.id, (m) => m.copyWith(failed: false));
      final updated = message.copyWith(failed: false);
      if (updated.isVoice) {
        await _deliverVoice(updated);
      } else {
        await _deliverText(updated);
      }
    } finally {
      _delivering.remove(message.id);
    }
  }

  /// Удалить своё сообщение: недоставленное локальное просто убираем,
  /// серверное — DELETE (правило: только автор), при ошибке возвращаем.
  Future<bool> deleteMessage(Message message) async {
    final current = state.value;
    if (current == null) return false;
    _setMessages([
      for (final m in current.messages)
        if (m.id != message.id) m,
    ]);
    unawaited(_db.deleteMessage(message.id));
    if (message.isLocal) return true;
    try {
      await _pb.collection('messages').delete(message.id);
      unawaited(_refreshChatPreview());
      return true;
    } catch (_) {
      // Не удалось на сервере — возвращаем сообщение на место.
      final now = state.value;
      if (now != null) {
        final restored = [...now.messages, message]
          ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
        _setMessages(restored);
        unawaited(_db.saveMessages([message]));
      }
      return false;
    }
  }

  /// После удаления сообщения: превью чата — по последнему оставшемуся,
  /// иначе очищаем (best-effort).
  Future<void> _refreshChatPreview() async {
    try {
      final page = await _pb
          .collection('messages')
          .getList(
            page: 1,
            perPage: 1,
            filter: 'chat="$chatId"',
            sort: '-created',
          );
      final latest = page.items.isEmpty ? null : page.items.first;
      await _pb
          .collection('chats')
          .update(
            chatId,
            body: {
              'last_message': latest == null
                  ? ''
                  : (latest.getStringValue('text').isNotEmpty
                        ? latest.getStringValue('text')
                        : 'Голосовое сообщение'),
              'last_sender': latest?.getStringValue('author') ?? '',
              if (latest != null)
                'last_message_at': latest.getStringValue('created'),
            },
          );
    } catch (_) {
      // Превью некритично.
    }
  }

  /// Превью чата в списке — best-effort (список обновится и realtime-событием).
  Future<void> _touchChatPreview(String preview) async {
    try {
      await _pb
          .collection('chats')
          .update(
            chatId,
            body: {
              'last_message': preview,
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
