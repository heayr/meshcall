import 'dart:async';
import 'dart:io' show File;
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:http/http.dart' as http;
import 'package:pocketbase/pocketbase.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'db/database.dart';

enum AuthStatus { unknown, unauthenticated, pending, active }

/// Id аккаунта основателя: подтверждает регистрации из приложения и
/// выдаёт пользователям право приглашать (can_invite).
const founderUserId = 'rm0nhq77s1c6qtr';

/// Этот пользователь — основатель? Галочку показываем всем, кто видит
/// его профиль (контакты, чаты), поэтому сравниваем id с константой.
bool isFounderId(String userId) => userId == founderUserId;

/// Валидация логина: кириллица и латиница (любой регистр), цифры и `_`
/// (4–32 символа). Совпадает с pattern-полем `username` на сервере
/// `^[A-Za-zА-Яа-яЁё0-9_]{4,32}$`.
String? validateUsername(String? v) {
  final s = (v ?? '').trim();
  if (s.isEmpty) return 'Введите логин';
  if (!RegExp(r'^[A-Za-zА-Яа-яЁё0-9_]{4,32}$').hasMatch(s)) {
    return 'Логин: буквы (рус/англ), цифры и _ (4–32 символа)';
  }
  return null;
}

class AuthState {
  const AuthState({
    required this.status,
    this.id = '',
    this.username,
    this.name,
    this.phone,
    this.avatarFile = '',
    this.canInvite = false,
    this.busy = false,
    this.error,
  });

  final AuthStatus status;

  /// Id записи пользователя (для URL аватара, сторис, звонков).
  final String id;

  /// Логин (username) — вместо email, персональные данные не собираем.
  final String? username;

  /// Имя и телефон профиля — для настроек и отображения имени.
  final String? name;
  final String? phone;

  /// Имя файла аватара (поле PB `avatar`); '' — нет аватара.
  final String avatarFile;

  /// Право приглашать пользователей в чаты (PB `can_invite`);
  /// выдаёт только основатель.
  final bool canInvite;

  /// Основатель — подтверждает регистрации и управляет правами.
  bool get isFounder => id == founderUserId;

  final bool busy;
  final String? error;
}

/// Клиент PocketBase; переопределяется в main() (создание асинхронное).
final pocketBaseProvider = Provider<PocketBase>(
  (ref) => throw UnimplementedError(
    'pocketBaseProvider должен быть overridden в main()',
  ),
);

final authControllerProvider = NotifierProvider<AuthController, AuthState>(
  AuthController.new,
);

class AuthController extends Notifier<AuthState> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  /// Последний известный статус — для офлайн-входа по кэшу.
  static const _statusKey = 'auth_status';
  static const _usernameKey = 'auth_username';
  static const _nameKey = 'auth_name';
  static const _phoneKey = 'auth_phone';
  static const _avatarKey = 'auth_avatar';
  static const _idKey = 'auth_id';
  static const _canInviteKey = 'auth_can_invite';

  Timer? _retry;
  Timer? _watchdog;

  @override
  AuthState build() {
    if (!_pb.authStore.isValid) {
      return const AuthState(status: AuthStatus.unauthenticated);
    }
    // Есть сохранённая сессия — проверяем её на сервере.
    Future.microtask(_refresh);
    // Страж: SDK может висеть без таймаута — через 6 с работаем
    // по кэшированному статусу либо просим вход заново.
    _watchdog = Timer(const Duration(seconds: 6), () async {
      if (state.status != AuthStatus.unknown) return;
      if (await _useCachedState()) return;
      state = const AuthState(
        status: AuthStatus.unauthenticated,
        error: 'Нет связи с сервером — войдите заново',
      );
    });
    return const AuthState(status: AuthStatus.unknown);
  }

  /// Повторная проверка статуса (поллинг на экране ожидания одобрения).
  Future<void> refresh() => _refresh();

  Future<void> _refresh() async {
    if (!_pb.authStore.isValid) {
      state = const AuthState(status: AuthStatus.unauthenticated);
      return;
    }
    try {
      final auth = await _pb.collection('users').authRefresh();
      _retry?.cancel();
      _retry = null;
      _watchdog?.cancel();
      final status = _statusOf(auth.record);
      final username = auth.record.getStringValue('username');
      final name = auth.record.getStringValue('name');
      final phone = auth.record.getStringValue('phone');
      final avatar = auth.record.getStringValue('avatar');
      final canInvite = auth.record.getBoolValue('can_invite');
      // Кэшируем статус — офлайн-вход по кэшу без сети.
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_statusKey, status.name);
      await prefs.setString(_usernameKey, username);
      await prefs.setString(_nameKey, name);
      await prefs.setString(_phoneKey, phone);
      await prefs.setString(_avatarKey, avatar);
      await prefs.setString(_idKey, auth.record.id);
      await prefs.setBool(_canInviteKey, canInvite);
      state = AuthState(
        status: status,
        id: auth.record.id,
        username: username,
        name: name,
        phone: phone,
        avatarFile: avatar,
        canInvite: canInvite,
      );
    } on ClientException catch (e) {
      if (e.statusCode == 401 || e.statusCode == 403) {
        _retry?.cancel();
        _retry = null;
        _pb.authStore.clear();
        state = const AuthState(
          status: AuthStatus.unauthenticated,
          error: 'Сессия истекла — войдите заново',
        );
      } else if (e.statusCode == 0) {
        // Соединение не установлено (сети нет/моргнула).
        // Если статус уже известен — работаем офлайн по кэшу,
        // иначе ретраим, пока статус не определён (splash).
        if (!await _useCachedState()) {
          _retry?.cancel();
          _retry = Timer(const Duration(seconds: 3), () {
            if (state.status == AuthStatus.unknown) _refresh();
          });
        }
      }
      // Прочие коды сервера — остаёмся на текущем экране, без retries.
    } catch (_) {
      // Прочие ошибки (сеть моргнула): кэш или ретрай, как выше.
      if (!await _useCachedState()) {
        _retry?.cancel();
        _retry = Timer(const Duration(seconds: 3), () {
          if (state.status == AuthStatus.unknown) _refresh();
        });
      }
    }
  }

  /// Применяет кэшированный статус при отсутствии сети. true — статус есть.
  Future<bool> _useCachedState() async {
    if (state.status != AuthStatus.unknown) return true;
    final prefs = await SharedPreferences.getInstance();
    final cached = prefs.getString(_statusKey);
    if (cached == null) return false;
    final status = AuthStatus.values.firstWhere((s) => s.name == cached);
    state = AuthState(
      status: status,
      id: prefs.getString(_idKey) ?? '',
      username: prefs.getString(_usernameKey),
      name: prefs.getString(_nameKey),
      phone: prefs.getString(_phoneKey),
      avatarFile: prefs.getString(_avatarKey) ?? '',
      canInvite: prefs.getBool(_canInviteKey) ?? false,
    );
    return true;
  }

  Future<void> login(String username, String password) async {
    state = AuthState(status: AuthStatus.unauthenticated, busy: true);
    try {
      final auth = await _pb
          .collection('users')
          .authWithPassword(username.trim(), password)
          .timeout(const Duration(seconds: 20));
      state = _fromRecord(auth.record);
    } on ClientException catch (e) {
      state = AuthState(
        status: AuthStatus.unauthenticated,
        error: _messageFor(e, login: true),
      );
    } catch (_) {
      state = const AuthState(
        status: AuthStatus.unauthenticated,
        error: 'Не удалось связаться с сервером — проверьте интернет',
      );
    }
  }

  Future<void> register(
    String username,
    String name,
    String password, {
    String phone = '',
  }) async {
    state = AuthState(status: AuthStatus.unauthenticated, busy: true);
    try {
      await _pb
          .collection('users')
          .create(
            body: {
              'username': username.trim(),
              'password': password,
              'passwordConfirm': password,
              'name': name.trim(),
              if (phone.trim().isNotEmpty) 'phone': phone.trim(),
            },
          )
          .timeout(const Duration(seconds: 20));
      // Регистрация не логинит автоматически — авторизуемся явно.
      final auth = await _pb
          .collection('users')
          .authWithPassword(username.trim(), password)
          .timeout(const Duration(seconds: 20));
      state = _fromRecord(auth.record);
    } on ClientException catch (e) {
      state = AuthState(
        status: AuthStatus.unauthenticated,
        error: _messageFor(e, login: false),
      );
    } catch (_) {
      state = const AuthState(
        status: AuthStatus.unauthenticated,
        error: 'Не удалось связаться с сервером — проверьте интернет',
      );
    }
  }

  /// Обновить профиль (имя, телефон). Правило update: только своя запись,
  /// без status/verified. Возвращает true при успехе.
  Future<bool> updateProfile({
    required String name,
    required String phone,
  }) async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return false;
    try {
      await _pb
          .collection('users')
          .update(myId, body: {'name': name.trim(), 'phone': phone.trim()});
      // authStore не обновляется автоматически — синхронизируем с сервером.
      final auth = await _pb.collection('users').authRefresh();
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_nameKey, auth.record.getStringValue('name'));
      await prefs.setString(_phoneKey, auth.record.getStringValue('phone'));
      state = _fromRecord(auth.record);
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Загрузить аватар (поле PB `users.avatar`, maxSize 2MB, jpeg/png/webp).
  /// Возвращает true при успехе; false — ошибка сети/сервера/поддержка.
  Future<bool> uploadAvatar(File image) async {
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return false;
    try {
      // Web: picked.path — blob URL, читаем через http; native — файл.
      final Uint8List bytes;
      if (kIsWeb) {
        final resp = await http.get(Uri.parse(image.path));
        if (resp.statusCode != 200) return false;
        bytes = resp.bodyBytes;
      } else {
        bytes = await image.readAsBytes();
      }
      final record = await _pb.collection('users').update(
        myId,
        body: {},
        files: [
          http.MultipartFile.fromBytes('avatar', bytes, filename: 'avatar.jpg'),
        ],
      );
      final avatar = record.getStringValue('avatar');
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_avatarKey, avatar);
      state = AuthState(
        status: _statusOf(record),
        id: record.id,
        username: record.getStringValue('username'),
        name: record.getStringValue('name'),
        phone: record.getStringValue('phone'),
        avatarFile: avatar,
        canInvite: record.getBoolValue('can_invite'),
      );
      return true;
    } catch (_) {
      return false;
    }
  }

  void logout() {
    final myId = _pb.authStore.record?.id ?? '';
    // Снимаем FCM-токен с аккаунта (best-effort), пока сессия ещё валидна:
    // иначе пуши старого пользователя продолжат приходить на устройство.
    if (myId.isNotEmpty) {
      unawaited(
        _pb
            .collection('users')
            .update(myId, body: {'fcm_token': ''})
            .then((_) {}, onError: (_) {}),
      );
    }
    // Чистим локальный кэш Drift — данные аккаунта не должны оставаться.
    unawaited(
      ref.read(appDatabaseProvider).clearAll().then((_) {}, onError: (_) {}),
    );
    _pb.authStore.clear();
    SharedPreferences.getInstance().then((prefs) {
      prefs.remove(_statusKey);
      prefs.remove(_usernameKey);
      prefs.remove(_nameKey);
      prefs.remove(_phoneKey);
      prefs.remove(_avatarKey);
      prefs.remove(_idKey);
      prefs.remove(_canInviteKey);
      prefs.remove('stories_seen');
    });
    state = const AuthState(status: AuthStatus.unauthenticated);
  }

  AuthStatus _statusOf(RecordModel? record) {
    final status = record?.getStringValue('status');
    return status == 'active' ? AuthStatus.active : AuthStatus.pending;
  }

  AuthState _fromRecord(RecordModel record) => AuthState(
    status: _statusOf(record),
    id: record.id,
    username: record.getStringValue('username'),
    name: record.getStringValue('name'),
    phone: record.getStringValue('phone'),
    avatarFile: record.getStringValue('avatar'),
    canInvite: record.getBoolValue('can_invite'),
  );

  /// Категоризация ошибок сервера: парсим field-ошибки PocketBase
  /// (`data: {поле: сообщение}`) в конкретные подсказки, а не общий текст.
  String _messageFor(ClientException e, {required bool login}) {
    if (login && (e.statusCode == 400 || e.statusCode == 401)) {
      return 'Неверный логин или пароль';
    }
    if (e.statusCode == 0) {
      return 'Нет связи с сервером — проверьте интернет';
    }
    if (e.statusCode == 400) {
      final err = _fieldError(e);
      if (err != null) {
        final msg = err.message.toLowerCase();
        switch (err.field) {
          case 'username':
            if (msg.contains('unique') ||
                msg.contains('занят') ||
                msg.contains('already')) {
              return 'Этот логин уже занят';
            }
            if (msg.contains('min') ||
                msg.contains('character') ||
                msg.contains('символ')) {
              return 'Логин: минимум 4 символа (буквы, цифры и _)';
            }
            return 'Некорректный логин';
          case 'password':
            return 'Пароль: минимум 6 символов';
          case 'passwordconfirm':
            return 'Пароли не совпадают';
          case 'name':
            return 'Введите имя';
          case 'phone':
            return 'Некорректный номер телефона';
        }
      }
      return 'Проверьте логин и пароль';
    }
    return 'Ошибка сервера (${e.statusCode}). Попробуйте позже';
  }

  /// Первая ошибка поля из PB-ответа 400 (`data: {поле: message|list|map}`).
  ({String field, String message})? _fieldError(ClientException e) {
    final data = e.response['data'];
    if (data is! Map) return null;
    for (final entry in data.entries) {
      final msg = _flattenError(entry.value);
      if (msg != null && msg.isNotEmpty) {
        return (field: entry.key.toString(), message: msg);
      }
    }
    return null;
  }

  /// Рекурсивно извлекает текст ошибки (String | List | Map).
  String? _flattenError(dynamic v) {
    if (v is String) return v;
    if (v is List) {
      for (final item in v) {
        final msg = _flattenError(item);
        if (msg != null) return msg;
      }
    }
    if (v is Map) {
      for (final item in v.values) {
        final msg = _flattenError(item);
        if (msg != null) return msg;
      }
    }
    return null;
  }
}
