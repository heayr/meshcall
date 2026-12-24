import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../models.dart';
import '../pb.dart';
import '../widgets/avatar.dart';

/// Bottom-sheet: выбор пользователей.
///
/// Одиночный режим (FAB «Новый чат», «Добавить контакт»): тап по строке —
/// [onPick], sheet закрывается сам.
///
/// Множественный режим ([multiSelect] = true, приглашение в чат): чекбоксы,
/// кнопка «Пригласить» внизу — [onPickMulti] со списком выбранных.
/// [excludeIds] — участников, которых не показываем (уже в чате).
///
/// Список всех пользователей подгружается один раз при открытии;
/// фильтр — по имени/логину/телефону, клиентский (пользователей немного).
class UserPickerSheet extends ConsumerStatefulWidget {
  const UserPickerSheet({
    super.key,
    required this.title,
    this.onPick,
    this.onPickMulti,
    this.multiSelect = false,
    this.excludeIds = const <String>{},
  }) : assert(
         multiSelect ? onPickMulti != null : onPick != null,
         'UserPickerSheet: нужен onPick (одиночный выбор) '
         'или onPickMulti (множественный)',
       );

  final String title;

  /// Одиночный выбор: вызывается при тапе; sheet закрывается сам.
  final void Function(UserOption)? onPick;

  /// Множественный выбор: вызывается кнопкой «Пригласить».
  final void Function(List<UserOption>)? onPickMulti;

  final bool multiSelect;

  /// Id пользователей, скрытых из списка (уже в чате).
  final Set<String> excludeIds;

  @override
  ConsumerState<UserPickerSheet> createState() => _UserPickerSheetState();
}

class _UserPickerSheetState extends ConsumerState<UserPickerSheet> {
  final _search = TextEditingController();
  final _selected = <String>{};
  late final Future<List<UserOption>> _users;
  bool _busy = false;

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
    return [
      for (final r in records)
        if (!widget.excludeIds.contains(r.id)) UserOption.fromRecord(r),
    ]..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
  }

  /// Множественный режим: пригласить выбранных и закрыть sheet.
  Future<void> _invite() async {
    if (_busy || _selected.isEmpty) return;
    setState(() => _busy = true);
    final options = (await _users)
        .where((u) => _selected.contains(u.id))
        .toList();
    if (!mounted) return;
    Navigator.of(context).pop();
    widget.onPickMulti!(options);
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
                      final selected = _selected.contains(user.id);
                      return ListTile(
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 4,
                          vertical: 4,
                        ),
                        onTap: widget.multiSelect
                            ? () => setState(() {
                                  selected
                                      ? _selected.remove(user.id)
                                      : _selected.add(user.id);
                                })
                            : () => widget.onPick!(user),
                        leading: widget.multiSelect
                            ? Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Avatar(
                                    name: user.name,
                                    radius: 20,
                                    imageUrl: avatarUrlFor(
                                      user.id,
                                      user.avatarFile,
                                    ),
                                  ),
                                  Checkbox(
                                    value: selected,
                                    onChanged: (_) => setState(() {
                                      selected
                                          ? _selected.remove(user.id)
                                          : _selected.add(user.id);
                                    }),
                                  ),
                                ],
                              )
                            : Avatar(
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
            if (widget.multiSelect) ...[
              const SizedBox(height: 12),
              FilledButton(
                onPressed: _busy || _selected.isEmpty ? null : _invite,
                child: _busy
                    ? const SizedBox(
                        width: 24,
                        height: 24,
                        child: CircularProgressIndicator(strokeWidth: 2.5),
                      )
                    : Text('Пригласить (${_selected.length})'),
              ),
            ],
          ],
        ),
      ),
    );
  }
}