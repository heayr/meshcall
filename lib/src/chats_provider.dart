import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'models.dart';

/// Список чатов текущего пользователя.
/// Realtime: подписка на `chats/*` (сервер фильтрует по ListRule —
/// приходят только события чатов, где пользователь состоит).
final chatsProvider = AsyncNotifierProvider<ChatsNotifier, List<Chat>>(
  ChatsNotifier.new,
);

class ChatsNotifier extends AsyncNotifier<List<Chat>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<Chat>> build() async {
    // Перестраиваемся при смене auth-статуса (вход/выход/одобрение).
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <Chat>[];
    }

    final myId = _pb.authStore.record?.id ?? '';
    final records = await _pb.collection('chats').getFullList(
      expand: 'members',
      sort: '-updated',
    );
    final chats = [for (final r in records) Chat.fromRecord(r, myId)]
      ..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));

    await _subscribe(myId);
    return chats;
  }

  Future<void> _subscribe(String myId) async {
    try {
      _unsubscribe = await _pb.collection('chats').subscribe(
        '*',
        (e) => _onEvent(e, myId),
        expand: 'members',
      );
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
  }
}

/// Сообщения одного чата (autoDispose: живёт, пока открыт экран чата).
final messagesProvider = AsyncNotifierProvider.autoDispose
    .family<MessagesNotifier, List<Message>, String>(
        (chatId) => MessagesNotifier(chatId),
      );

class MessagesNotifier extends AsyncNotifier<List<Message>> {
  MessagesNotifier(this.chatId);

  final String chatId;

  PocketBase get _pb => ref.read(pocketBaseProvider);

  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<Message>> build() async {
    final records = await _pb.collection('messages').getFullList(
      filter: 'chat="$chatId"',
      sort: 'created',
    );
    final messages = [for (final r in records) Message.fromRecord(r)]
      ..sort((a, b) => a.createdAt.compareTo(b.createdAt));

    await _subscribe();
    return messages;
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe = await _pb.collection('messages').subscribe(
        '*',
        _onEvent,
        filter: 'chat="$chatId"',
      );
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
    final next = [...current];
    switch (e.action) {
      case 'delete':
        next.removeWhere((m) => m.id == message.id);
      case 'create':
      case 'update':
        final i = next.indexWhere((m) => m.id == message.id);
        if (i >= 0) {
          next[i] = message;
        } else {
          next.add(message);
        }
    }
    next.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    state = AsyncData(next);
  }

  /// Отправка: сразу добавляем сообщение в список (оптимистично),
  /// realtime-событие затем заменит запись по id.
  /// Превью чата обновляется best-effort (список чатов отразит его
  /// своим realtime-событием `chats/*`).
  Future<void> send(String text) async {
    final record = await _pb.collection('messages').create(body: {
      'chat': chatId,
      // Правило create требует author = @request.auth.id.
      'author': _pb.authStore.record?.id ?? '',
      'text': text,
    });
    final message = Message.fromRecord(record);

    final current = state.value ?? const <Message>[];
    final next = [...current];
    final i = next.indexWhere((m) => m.id == message.id);
    if (i >= 0) {
      next[i] = message;
    } else {
      next.add(message);
    }
    next.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    state = AsyncData(next);

    try {
      await _pb.collection('chats').update(chatId, body: {
        'last_message': text,
        'last_sender': _pb.authStore.record?.id ?? '',
        'last_message_at': DateTime.now().toUtc().toIso8601String(),
      });
    } catch (_) {
      // Превью некритично: подтянется событием или при следующем входе.
    }
  }
}