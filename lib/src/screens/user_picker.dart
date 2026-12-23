import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../models.dart';
import '../pb.dart';
import '../widgets/avatar.dart';

/// Bottom-sheet: выбор собеседника (FAB «Новый чат», «Добавить контакт»).
///
/// Список всех пользователей подгружается один раз при открытии;
/// фильтр — по имени/логину, клиентский (пользователей немного).
class UserPickerSheet extends ConsumerStatefulWidget {
  const UserPickerSheet({super.key, required this.title, required this.onPick});

  final String title;

  /// Вызывается при выборе пользователя;-sheet закрывается сам.
  final void Function(UserOption) onPick;

  @override
  ConsumerState<UserPickerSheet> createState() => _UserPickerSheetState();
}

class _UserPickerSheetState extends ConsumerState<UserPickerSheet> {
  final _search = TextEditingController();
  late final Future<List<UserOption>> _users;

  @override
  void initState() {
    super.initState();
    _users = _load();
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<List<UserOption>> _load() async {
    final pb = ref.read(pocketBaseProvider);
    final myId = pb.authStore.record?.id ?? '';
    // Список пользователей открыт всем аутентифицированным (listRule);
    // себя исключаем — писать себе чат бессмысленно.
    final records = await pb
        .collection('users')
        .getFullList(filter: 'id != "$myId"', fields: 'id,name,username,phone');
    return [for (final r in records) UserOption.fromRecord(r)]
      ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 16, 16, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: .stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(widget.title, style: theme.textTheme.titleLarge),
                ),
                IconButton(
                  icon: const Icon(Icons.close_rounded),
                  tooltip: 'Закрыть',
                  onPressed: () => Navigator.of(context).pop(),
                ),
              ],
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _search,
              onChanged: (_) => setState(() {}),
              decoration: const InputDecoration(
                hintText: 'Имя, логин или телефон',
                prefixIcon: Icon(Icons.search),
                isDense: true,
              ),
            ),
            const SizedBox(height: 8),
            Flexible(
              child: FutureBuilder<List<UserOption>>(
                future: _users,
                builder: (context, snapshot) {
                  if (snapshot.connectionState != ConnectionState.done) {
                    return const Padding(
                      padding: EdgeInsets.all(32),
                      child: Center(child: CircularProgressIndicator()),
                    );
                  }
                  if (snapshot.hasError) {
                    return Padding(
                      padding: const EdgeInsets.all(32),
                      child: Center(
                        child: Text(
                          'Не удалось загрузить пользователей',
                          style: theme.textTheme.bodyMedium?.copyWith(
                            color: theme.colorScheme.onSurfaceVariant,
                          ),
                        ),
                      ),
                    );
                  }

                  final query = _search.text.trim().toLowerCase();
                  final visible = query.isEmpty
                      ? snapshot.data!
                      : snapshot.data!
                            .where(
                              (u) =>
                                  u.name.toLowerCase().contains(query) ||
                                  u.username.toLowerCase().contains(query) ||
                                  u.phone.toLowerCase().contains(query),
                            )
                            .toList();

                  if (visible.isEmpty) {
                    return Padding(
                      padding: const EdgeInsets.all(32),
                      child: Center(
                        child: Text(
                          'Никого не найдено',
                          style: theme.textTheme.bodyMedium?.copyWith(
                            color: theme.colorScheme.onSurfaceVariant,
                          ),
                        ),
                      ),
                    );
                  }

                  return ListView.separated(
                    shrinkWrap: true,
                    itemCount: visible.length,
                    separatorBuilder: (_, _) => const Divider(height: 1),
                    itemBuilder: (_, i) {
                      final user = visible[i];
                      return ListTile(
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 4,
                          vertical: 4,
                        ),
                        onTap: () => widget.onPick(user),
                        leading: Avatar(
                          name: user.name,
                          radius: 20,
                          imageUrl: avatarUrlFor(user.id, user.avatarFile),
                        ),
                        title: Text(
                          user.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.titleSmall,
                        ),
                        // Подзаголовок: логин, иначе телефон.
                        subtitle:
                            (user.username.isNotEmpty || user.phone.isNotEmpty)
                            ? Text(
                                user.username.isNotEmpty
                                    ? user.username
                                    : user.phone,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.bodySmall?.copyWith(
                                  color: theme.colorScheme.onSurfaceVariant,
                                ),
                              )
                            : null,
                      );
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}
