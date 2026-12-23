import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';
import 'package:shared_preferences/shared_preferences.dart';

enum AuthStatus { unknown, unauthenticated, pending, active }

class AuthState {
  const AuthState({
    required this.status,
    this.email,
    this.busy = false,
    this.error,
  });

  final AuthStatus status;
  final String? email;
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
  static const _emailKey = 'auth_email';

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
      final email = auth.record.getStringValue('email');
      // Кэшируем статус — офлайн-вход по кэшу без сети.
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_statusKey, status.name);
      await prefs.setString(_emailKey, email);
      state = AuthState(status: status, email: email);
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
    state = AuthState(status: status, email: prefs.getString(_emailKey));
    return true;
  }

  Future<void> login(String email, String password) async {
    state = AuthState(status: AuthStatus.unauthenticated, busy: true);
    try {
      final auth = await _pb
          .collection('users')
          .authWithPassword(email.trim(), password);
      state = AuthState(
        status: _statusOf(auth.record),
        email: auth.record.getStringValue('email'),
      );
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

  Future<void> register(String email, String password) async {
    state = AuthState(status: AuthStatus.unauthenticated, busy: true);
    try {
      await _pb
          .collection('users')
          .create(body: {'email': email.trim(), 'password': password});
      // Регистрация не логинит автоматически — авторизуемся явно.
      final auth = await _pb
          .collection('users')
          .authWithPassword(email.trim(), password);
      state = AuthState(
        status: _statusOf(auth.record),
        email: auth.record.getStringValue('email'),
      );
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

  void logout() {
    _pb.authStore.clear();
    SharedPreferences.getInstance().then((prefs) {
      prefs.remove(_statusKey);
      prefs.remove(_emailKey);
    });
    state = const AuthState(status: AuthStatus.unauthenticated);
  }

  AuthStatus _statusOf(RecordModel? record) {
    final status = record?.getStringValue('status');
    return status == 'active' ? AuthStatus.active : AuthStatus.pending;
  }

  String _messageFor(ClientException e, {required bool login}) {
    if (login && (e.statusCode == 400 || e.statusCode == 401)) {
      return 'Неверный email или пароль';
    }
    if (!login && e.statusCode == 400) {
      final data = e.response['data'];
      if (data is Map && data.containsKey('email')) {
        return 'Этот email уже зарегистрирован';
      }
      return 'Проверьте email и пароль (минимум 8 символов)';
    }
    return 'Ошибка сервера (${e.statusCode}). Попробуйте позже';
  }
}
