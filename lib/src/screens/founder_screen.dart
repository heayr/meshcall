import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pocketbase/pocketbase.dart';

import '../auth_controller.dart';
import '../pb.dart';
import '../widgets/avatar.dart';

/// Панель основателя: подтверждение заявок на регистрацию и выдача права
/// приглашать пользователей в чаты (`can_invite`). Видна только аккаунту
/// [founderUserId] (серверные правила это дублируют).
class FounderScreen extends ConsumerStatefulWidget {
  const FounderScreen({super.key});

  @override
  ConsumerState<FounderScreen> createState() => _FounderScreenState();
}

class _FounderScreenState extends ConsumerState<FounderScreen> {
  late Future<_FounderData> _data = _load();

  /// Id пользователя с выполняющимся действием (блокируем его строку).
  String? _busyId;

  Future<_FounderData> _load() async {
    final pb = ref.read(pocketBaseProvider);
    // Заявки: всё, что не одобрено (status != 'active'), кроме себя.
    final pending = await pb.collection('users').getFullList(
      filter: 'status != "active" && id != "$founderUserId"',
      sort: '-created',
    );
    // Активные пользователи — для выдачи can_invite.
    final active = await pb.collection('users').getFullList(
      filter: 'status = "active" && id != "$founderUserId"',
      sort: '-created',
    );
    return _FounderData(pending: pending, active: active);
  }

  /// Одобрить заявку: status = 'active' (серверная updateRule — основатель).
  Future<void> _approve(RecordModel user) async {
    setState(() => _busyId = user.id);
    try {
      await ref
          .read(pocketBaseProvider)
          .collection('users')
          .update(user.id, body: {'status': 'active'});
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Не удалось одобрить — проверьте связь')),
        );
      }
    }
    if (!mounted) return;
    setState(() {
      _busyId = null;
      _data = _load();
    });
  }

  /// Отклонить заявку: удаление записи (с подтверждением).
  Future<void> _reject(RecordModel user) async {
    final name = _displayName(user);
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Отклонить заявку?'),
        content: Text('Аккаунт «$name» будет удалён.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Отмена'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Отклонить'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;

    setState(() => _busyId = user.id);
    try {
      await ref.read(pocketBaseProvider).collection('users').delete(user.id);
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Не удалось отклонить — проверьте связь'),
          ),
        );
      }
    }
    if (!mounted) return;
    setState(() {
      _busyId = null;
      _data = _load();
    });
  }

  /// Выдать/забрать право приглашать (can_invite).
  Future<void> _toggleInvite(RecordModel user, bool value) async {
    setState(() => _busyId = user.id);
    try {
      await ref
          .read(pocketBaseProvider)
          .collection('users')
          .update(user.id, body: {'can_invite': value});
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Не удалось изменить право — проверьте связь'),
          ),
        );
      }
    }
    if (!mounted) return;
    setState(() {
      _busyId = null;
      _data = _load();
    });
  }

  String _displayName(RecordModel user) {
    final name = user.getStringValue('name');
    if (name.isNotEmpty) return name;
    final username = user.getStringValue('username');
    return username.isEmpty ? user.id : username;
  }

  String _fmtDate(String created) {
    // PocketBase autodate: '2006-01-02 15:04:05.000Z'.
    final dt = DateTime.tryParse(created.replaceFirst(' ', 'T'));
    if (dt == null) return '';
    final l = dt.toLocal();
    String p(int n) => n.toString().padLeft(2, '0');
    return '${p(l.day)}.${p(l.month)}.${l.year}';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final auth = ref.watch(authControllerProvider);

    // Доступ только у основателя (серверные правила всё равно отсекуют).
    if (!auth.isFounder) {
      return Scaffold(
        appBar: AppBar(title: const Text('Панель основателя')),
        body: Center(
          child: Text(
            'Раздел доступен только основателю',
            style: theme.textTheme.bodyLarge,
          ),
        ),
      );
    }

    return Scaffold(
      appBar: AppBar(
        title: const Text('Панель основателя'),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh_rounded),
            tooltip: 'Обновить',
            onPressed: () => setState(() => _data = _load()),
          ),
        ],
      ),
      body: SafeArea(
        child: FutureBuilder<_FounderData>(
          future: _data,
          builder: (context, snapshot) {
            if (snapshot.connectionState != ConnectionState.done) {
              return const Center(child: CircularProgressIndicator());
            }
            if (snapshot.hasError) {
              return Center(
                child: Column(
                  mainAxisAlignment: .center,
                  spacing: 16,
                  children: [
                    Text(
                      'Не удалось загрузить данные',
                      style: theme.textTheme.bodyLarge,
                    ),
                    FilledButton.tonal(
                      onPressed: () => setState(() => _data = _load()),
                      child: const Text('Повторить'),
                    ),
                  ],
                ),
              );
            }

            final data = snapshot.data!;
            return ListView(
              padding: const EdgeInsets.all(16),
              children: [
                // --- Заявки на регистрацию ---
                Text(
                  'Заявки на регистрацию (${data.pending.length})',
                  style: theme.textTheme.titleMedium,
                ),
                const SizedBox(height: 8),
                if (data.pending.isEmpty)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 16),
                    child: Text(
                      'Новых заявок нет',
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: theme.colorScheme.onSurfaceVariant,
                      ),
                    ),
                  )
                else
                  ...data.pending.map(
                    (user) => _pendingTile(context, theme, user),
                  ),
                const SizedBox(height: 24),

                // --- Право приглашать ---
                Text(
                  'Право приглашать в чаты (${data.active.length})',
                  style: theme.textTheme.titleMedium,
                ),
                const SizedBox(height: 8),
                if (data.active.isEmpty)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 16),
                    child: Text(
                      'Активных пользователей нет',
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: theme.colorScheme.onSurfaceVariant,
                      ),
                    ),
                  )
                else
                  ...data.active.map((user) => _inviteTile(context, user)),
              ],
            );
          },
        ),
      ),
    );
  }

  /// Строка заявки: имя/логин/телефон/дата + «Одобрить» / «Отклонить».
  Widget _pendingTile(BuildContext context, ThemeData theme, RecordModel user) {
    final busy = _busyId == user.id;
    final name = _displayName(user);
    final username = user.getStringValue('username');
    final phone = user.getStringValue('phone');
    final created = _fmtDate(user.getStringValue('created'));

    final subtitle = [
      if (username.isNotEmpty) username,
      if (phone.isNotEmpty) phone,
      if (created.isNotEmpty) created,
    ].join(' · ');

    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
        child: Row(
          spacing: 12,
          children: [
            Avatar(
              name: name,
              radius: 20,
              imageUrl: avatarUrlFor(user.id, user.getStringValue('avatar')),
            ),
            Expanded(
              child: Column(
                crossAxisAlignment: .start,
                spacing: 2,
                children: [
                  Text(
                    name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.titleSmall,
                  ),
                  Text(
                    subtitle,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
            ),
            IconButton(
              icon: const Icon(Icons.check_circle_outline_rounded),
              tooltip: 'Одобрить',
              onPressed: busy ? null : () => _approve(user),
            ),
            IconButton(
              icon: const Icon(Icons.cancel_outlined),
              tooltip: 'Отклонить',
              onPressed: busy ? null : () => _reject(user),
            ),
          ],
        ),
      ),
    );
  }

  /// Строка активного пользователя: переключатель can_invite.
  Widget _inviteTile(BuildContext context, RecordModel user) {
    final theme = Theme.of(context);
    final busy = _busyId == user.id;
    final name = _displayName(user);
    final username = user.getStringValue('username');
    final canInvite = user.getBoolValue('can_invite');

    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: Avatar(
        name: name,
        radius: 20,
        imageUrl: avatarUrlFor(user.id, user.getStringValue('avatar')),
      ),
      title: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Text(
        username.isNotEmpty ? username : 'может приглашать в чаты',
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: theme.textTheme.bodySmall?.copyWith(
          color: theme.colorScheme.onSurfaceVariant,
        ),
      ),
      trailing: busy
          ? const SizedBox(
              width: 24,
              height: 24,
              child: Center(child: CircularProgressIndicator(strokeWidth: 2.5)),
            )
          : Switch(
              value: canInvite,
              onChanged: (v) => _toggleInvite(user, v),
            ),
    );
  }
}

class _FounderData {
  const _FounderData({required this.pending, required this.active});

  final List<RecordModel> pending;
  final List<RecordModel> active;
}