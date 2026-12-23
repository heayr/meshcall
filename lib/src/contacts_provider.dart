import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'db/database.dart';
import 'models.dart';

/// Список контактов текущего пользователя.
/// Realtime: подписка на `contacts/*` (сервер фильтрует по ListRule —
/// приходят только события контактов владельца).
final contactsProvider = AsyncNotifierProvider<ContactsNotifier, List<Contact>>(
  ContactsNotifier.new,
);

class ContactsNotifier extends AsyncNotifier<List<Contact>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);
  AppDatabase get _db => ref.read(appDatabaseProvider);

  UnsubscribeFunc? _unsubscribe;

  @override
  Future<List<Contact>> build() async {
    // Перестраиваемся при смене auth-статуса (вход/выход/одобрение).
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <Contact>[];
    }

    // Кэш показываем сразу — быстрый холодный старт и офлайн-режим.
    final cached = await _db.contacts();
    if (cached.isNotEmpty) {
      state = AsyncData(cached);
    }

    List<Contact> contacts;
    try {
      final records = await _pb
          .collection('contacts')
          .getFullList(expand: 'contact');
      contacts = [for (final r in records) Contact.fromRecord(r)]
        ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
      await _db.saveContacts(contacts);
    } catch (_) {
      // Офлайн: отдаём кэш, если он есть; иначе ошибка.
      if (cached.isNotEmpty) return cached;
      rethrow;
    }

    await _subscribe();
    return contacts;
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe = await _pb
          .collection('contacts')
          .subscribe('*', _onEvent, expand: 'contact');
      ref.onDispose(() => _unsubscribe?.call());
    } catch (_) {
      // Реалтайм недоступен — список работает, обновится при пересборке.
    }
  }

  void _onEvent(RecordSubscriptionEvent e) {
    final record = e.record;
    if (record == null) return;
    final current = state.value;
    if (current == null) return;

    final incoming = Contact.fromRecord(record);
    final next = [...current];
    switch (e.action) {
      case 'delete':
        next.removeWhere((c) => c.id == incoming.id);
      case 'create':
      case 'update':
        final i = next.indexWhere((c) => c.id == incoming.id);
        // Событие без expand.contact — имя/логин/телефон берём из уже
        // известной записи.
        final known = i >= 0 ? current[i] : null;
        final resolved = incoming.username.isEmpty && known != null
            ? Contact(
                id: incoming.id,
                userId: incoming.userId,
                name: known.name,
                username: known.username,
                phone: known.phone,
              )
            : incoming;
        if (i < 0) {
          next.add(resolved);
        } else {
          next[i] = resolved;
        }
    }
    next.sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    state = AsyncData(next);

    // Кэш: сохраняем изменение fire-and-forget.
    if (e.action == 'delete') {
      _db.deleteContact(incoming.id);
    } else {
      final i = next.indexWhere((c) => c.id == incoming.id);
      if (i >= 0) _db.saveContacts([next[i]]);
    }
  }

  /// Добавить пользователя в контакты. Повторное добавление — no-op.
  Future<void> add(UserOption user) async {
    final myId = _pb.authStore.record?.id ?? '';
    final current = state.value ?? const <Contact>[];
    if (current.any((c) => c.userId == user.id)) return;

    // Правило create: owner = @request.auth.id && contact != owner.
    final record = await _pb
        .collection('contacts')
        .create(body: {'owner': myId, 'contact': user.id});

    // Оптимистично: список обновится realtime-событием, кэш — сразу.
    final contact = Contact(
      id: record.id,
      userId: user.id,
      name: user.name,
      username: user.username,
      phone: user.phone,
    );
    final next = [...current, contact]
      ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    state = AsyncData(next);
    _db.saveContacts([contact]);
  }

  /// Удалить контакт (правило delete: owner = @request.auth.id).
  Future<void> remove(Contact contact) async {
    await _pb.collection('contacts').delete(contact.id);

    final current = state.value ?? const <Contact>[];
    final next = [...current]..removeWhere((c) => c.id == contact.id);
    state = AsyncData(next);
    _db.deleteContact(contact.id);
  }
}
