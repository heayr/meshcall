import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:pocketbase/pocketbase.dart';

import 'models.dart';

/// Канал к нативному Android-коду: чтение телефонной книги.
const MethodChannel kContactsChannel = MethodChannel('meshcall/contacts');

/// Доступен ли импорт телефонной книги (реализован только для Android).
bool get phonebookSupported => !kIsWeb && Platform.isAndroid;

/// Достаточно ли введённого запроса для поиска на сервере.
///
/// Сервер ищет только точное совпадение логина (без @) или телефона,
/// поэтому не дёргаем его на каждой букве.
bool canSearchUsers(String query) {
  final q = query.trim();
  if (q.isEmpty) return false;
  final digits = q.replaceAll(RegExp(r'[^0-9]'), '');
  if (digits.length >= 10) return true;
  final username = q.replaceFirst(RegExp(r'^@+'), '');
  // Логин: 4–32 буквы (рус/англ), цифры или _. Недонабранный телефон
  // с «+», пробелами или скобками поиском не считаем.
  return RegExp(
    r'^[A-Za-zА-Яа-яЁё0-9_]{4,32}$',
  ).hasMatch(username);
}

/// Запрос к серверному поиску `/api/meshcall/find-users`.
///
/// Обычным пользователям общий список пользователей недоступен: роут
/// возвращает только точные совпадения по логину/телефону либо пакетно
/// по номерам из телефонной книги. Публичные поля: id, name, username, avatar.
Future<List<UserOption>> findUsers(
  PocketBase pb, {
  String query = '',
  List<String> phones = const [],
}) async {
  final q = query.trim();
  if (q.isEmpty && phones.isEmpty) return const [];
  final body = <String, dynamic>{
    if (q.isNotEmpty) 'q': q,
    if (phones.isNotEmpty) 'phones': phones,
  };
  final data = await pb.send<dynamic>(
    '/api/meshcall/find-users',
    method: 'POST',
    body: body,
  );
  final items = data is Map ? data['items'] : null;
  if (items is! List) return const [];
  final result = <UserOption>[];
  for (final item in items) {
    if (item is! Map) continue;
    final user = UserOption.fromJson(Map<String, dynamic>.from(item));
    if (user.id.isNotEmpty) result.add(user);
  }
  return result;
}

/// Контакт телефонной книги: имя и список номеров.
class PhonebookContact {
  const PhonebookContact({required this.name, required this.phones});

  final String name;
  final List<String> phones;
}

/// Прочитать контакты устройства (только Android; на других — пусто).
Future<List<PhonebookContact>> readPhonebookContacts() async {
  if (!phonebookSupported) return const [];
  final raw = await kContactsChannel.invokeListMethod<dynamic>('getContacts');
  if (raw == null) return const [];
  final result = <PhonebookContact>[];
  for (final item in raw) {
    if (item is! Map) continue;
    final name = (item['name'] ?? '').toString();
    final phones = <String>[];
    final rawPhones = item['phones'];
    if (rawPhones is List) {
      for (final p in rawPhones) {
        final s = (p ?? '').toString().trim();
        if (s.isNotEmpty) phones.add(s);
      }
    }
    if (phones.isEmpty) continue;
    result.add(PhonebookContact(name: name, phones: phones));
  }
  return result;
}

/// Найти пользователей Meshcall по номерам из телефонной книги.
Future<List<UserOption>> findUsersFromPhonebook(PocketBase pb) async {
  final contacts = await readPhonebookContacts();
  final phones = <String>[];
  final seen = <String>{};
  for (final contact in contacts) {
    for (final phone in contact.phones) {
      if (seen.add(phone)) phones.add(phone);
      if (phones.length >= 5000) break;
    }
    if (phones.length >= 5000) break;
  }
  if (phones.isEmpty) return const [];
  return findUsers(pb, phones: phones);
}
