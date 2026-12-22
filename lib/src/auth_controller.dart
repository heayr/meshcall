import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

enum AuthStatus { unknown, unauthenticated, pending, active }

class AuthState {
  const AuthState({required this.status, this.email, this.busy = false, this.error});

  final AuthStatus status;
  final String? email;
  final bool busy;
  final String? error;
}

/// Клиент PocketBase; переопределяется в main() (создание асинхронное).
final pocketBaseProvider = Provider<PocketBase>(
  (ref) => throw UnimplementedError('pocketBaseProvider должен быть overridden в main()'),
);

final authControllerProvider = NotifierProvider<AuthController, AuthState>(AuthController.new);

class AuthController extends Notifier<AuthState> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  Timer? _retry;

  @override
  AuthState build() {
    if (!_pb.authStore.isValid) {
      return const AuthState(status: AuthStatus.unauthenticated);
    }
    // Есть сохранённая сессия — проверяем её на сервере.
    Future.microtask(_refresh);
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
      state = AuthState(
        status: _statusOf(auth.record),
        email: auth.record.getStringValue('email'),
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
        // Соединение не установлено (сети нет/моргнула) — SDK отдаёт 0.
        // Ретраим, пока статус не определён (splash).
        _retry?.cancel();
        _retry = Timer(const Duration(seconds: 3), () {
          if (state.status == AuthStatus.unknown) _refresh();
        });
      }
      // Прочие коды сервера — остаёмся на текущем экране, без retries.
    } catch (_) {
      // Прочие ошибки (сеть моргнула): ретраим, пока статус не определён (splash).
      _retry?.cancel();
      _retry = Timer(const Duration(seconds: 3), () {
        if (state.status == AuthStatus.unknown) _refresh();
      });
    }
  }

  Future<void> login(String email, String password) async {
    state = AuthState(status: AuthStatus.unauthenticated, busy: true);
    try {
      final auth = await _pb.collection('users').authWithPassword(email.trim(), password);
      state = AuthState(
        status: _statusOf(auth.record),
        email: auth.record.getStringValue('email'),
      );
    } on ClientException catch (e) {
      state = AuthState(status: AuthStatus.unauthenticated, error: _messageFor(e, login: true));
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
      await _pb.collection('users').create(body: {
        'email': email.trim(),
        'password': password,
      });
      // Регистрация не логинит автоматически — авторизуемся явно.
      final auth = await _pb.collection('users').authWithPassword(email.trim(), password);
      state = AuthState(
        status: _statusOf(auth.record),
        email: auth.record.getStringValue('email'),
      );
    } on ClientException catch (e) {
      state = AuthState(status: AuthStatus.unauthenticated, error: _messageFor(e, login: false));
    } catch (_) {
      state = const AuthState(
        status: AuthStatus.unauthenticated,
        error: 'Не удалось связаться с сервером — проверьте интернет',
      );
    }
  }

  void logout() {
    _pb.authStore.clear();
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
