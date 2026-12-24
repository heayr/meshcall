import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import 'auth_controller.dart';
import 'models.dart';

/// История звонков текущего пользователя (коллекция `calls`).
///
/// Серверный listRule отдаёт только вызовы, где я caller или callee.
/// Realtime-подписка обновляет список при начале/приёме/завершении звонка.
final callHistoryProvider =
    AsyncNotifierProvider<CallHistoryNotifier, List<CallHistoryEntry>>(
      CallHistoryNotifier.new,
    );

class CallHistoryNotifier extends AsyncNotifier<List<CallHistoryEntry>>
    with WidgetsBindingObserver {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  UnsubscribeFunc? _unsubscribe;
  Timer? _debounce;
  bool _disposed = false;

  @override
  Future<List<CallHistoryEntry>> build() async {
    final status = ref.watch(
      authControllerProvider.select((s) => s.status),
    );
    if (status != AuthStatus.active) {
      return const <CallHistoryEntry>[];
    }
    WidgetsBinding.instance.addObserver(this);
    ref.onDispose(() {
      _disposed = true;
      _debounce?.cancel();
      _debounce = null;
      WidgetsBinding.instance.removeObserver(this);
      _unsubscribe?.call();
      _unsubscribe = null;
    });

    final myId = _pb.authStore.record?.id ?? '';
    final items = await _fetch(myId);
    if (!_disposed) await _subscribe();
    return items;
  }

  Future<List<CallHistoryEntry>> _fetch(String myId) async {
    if (myId.isEmpty) return const <CallHistoryEntry>[];
    final records = await _pb
        .collection('calls')
        .getFullList(
          filter: 'caller="$myId" || callee="$myId"',
          sort: '-created',
          expand: 'caller,callee',
          // Только нужные поля: без email/fcm_token/phone раскрытых юзеров.
          fields:
              'id,chat,caller,callee,status,created,updated,accepted_at,'
              'expand.caller.id,expand.caller.name,expand.caller.username,'
              'expand.caller.avatar,expand.callee.id,expand.callee.name,'
              'expand.callee.username,expand.callee.avatar',
        );
    return [
      for (final r in records) CallHistoryEntry.fromRecord(r, myId),
    ];
  }

  Future<void> _subscribe() async {
    try {
      _unsubscribe = await _pb
          .collection('calls')
          .subscribe('*', (_) => _scheduleRefresh());
    } catch (_) {
      // Реалтайм недоступен — список обновится при возврате в приложение.
    }
  }

  void _scheduleRefresh() {
    _debounce?.cancel();
    _debounce = Timer(
      const Duration(milliseconds: 250),
      () => unawaited(refresh()),
    );
  }

  /// Перечитать историю звонков (без экрана загрузки).
  Future<void> refresh() async {
    if (_disposed) return;
    final myId = _pb.authStore.record?.id ?? '';
    if (myId.isEmpty) return;
    try {
      final items = await _fetch(myId);
      if (!_disposed) state = AsyncData(items);
    } catch (_) {
      // Офлайн — остаёмся на текущем списке.
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) unawaited(refresh());
  }
}
