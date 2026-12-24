import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../chats_provider.dart';
import '../models.dart';
import '../auth_controller.dart';
import '../pb.dart';
import '../user_search.dart';
import '../widgets/avatar.dart';

/// Bottom-sheet «Новый чат»: личный чат 1-на-1 или группа.
///
/// Возвращает id созданного чата (Navigator.pop(chatId)).
/// Люди ищутся только по точному логину/телефону (общий список скрыт).
/// Группу можно создать с выбранными участниками или без них — тогда
/// участников добавляют позже кнопкой «Пригласить» в чате (создатель может).
class NewChatSheet extends ConsumerStatefulWidget {
  const NewChatSheet({super.key});

  @override
  ConsumerState<NewChatSheet> createState() => _NewChatSheetState();
}

class _NewChatSheetState extends ConsumerState<NewChatSheet> {
  final _name = TextEditingController();
  final _search = TextEditingController();
  final _selected = <String, UserOption>{};
  Timer? _debounce;
  bool _isGroup = false;
  List<UserOption> _results = const [];
  bool _loading = false;
  bool _searched = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _debounce?.cancel();
    _name.dispose();
    _search.dispose();
    super.dispose();
  }

  void _onQueryChanged(String value) {
    _debounce?.cancel();
    final q = value.trim();
    if (q.isEmpty || !canSearchUsers(q)) {
      setState(() {
        _results = const [];
        _searched = false;
        _loading = false;
        _error = null;
      });
      return;
    }
    setState(() {});
    _debounce = Timer(const Duration(milliseconds: 350), () => _searchNow());
  }

  Future<void> _searchNow() async {
    _debounce?.cancel();
    final query = _search.text.trim();
    if (!canSearchUsers(query)) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final users = await findUsers(ref.read(pocketBaseProvider), query: query);
      if (!mounted || _search.text.trim() != query) return;
      setState(() {
        _results = users;
        _searched = true;
        _loading = false;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _results = const [];
        _searched = true;
        _loading = false;
        _error = 'Не удалось выполнить поиск. Проверьте связь';
      });
    }
  }

  Future<void> _openPersonal(UserOption user) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final chatId = await ref
          .read(chatsProvider.notifier)
          .openChatWith(user);
      if (!mounted) return;
      Navigator.of(context).pop(chatId);
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = 'Не удалось создать чат. Проверьте связь';
      });
    }
  }

  Future<void> _createGroup() async {
    if (_busy) return;
    final name = _name.text.trim();
    if (name.isEmpty) {
      setState(() => _error = 'Введите название группы');
      return;
    }
    final nameError = validateChatName(name);
    if (nameError != null) {
      setState(() => _error = nameError);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final chatId = await ref
          .read(chatsProvider.notifier)
          .createGroup(
            name: name,
            memberIds: [for (final id in _selected.keys) id],
          );
      if (!mounted) return;
      Navigator.of(context).pop(chatId);
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = 'Не удалось создать группу. Проверьте связь';
      });
    }
  }

  void _toggle(UserOption user) {
    setState(() {
      if (_selected.containsKey(user.id)) {
        _selected.remove(user.id);
      } else {
        _selected[user.id] = user;
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final height = MediaQuery.sizeOf(context).height * 0.86;
    final query = _search.text.trim();
    final ready = canSearchUsers(query);

    return SafeArea(
      child: Padding(
        padding: EdgeInsets.only(
          bottom: MediaQuery.of(context).viewInsets.bottom,
        ),
        child: SizedBox(
          height: height,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 16),
            child: Column(
              crossAxisAlignment: .stretch,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'Новый чат',
                        style: theme.textTheme.titleLarge,
                      ),
                    ),
                    IconButton(
                      icon: const Icon(Icons.close_rounded),
                      tooltip: 'Закрыть',
                      onPressed: () => Navigator.of(context).pop(),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                SegmentedButton<bool>(
                  segments: const [
                    ButtonSegment(
                      value: false,
                      icon: Icon(Icons.person_outline_rounded),
                      label: Text('Личный'),
                    ),
                    ButtonSegment(
                      value: true,
                      icon: Icon(Icons.group_outlined),
                      label: Text('Группа'),
                    ),
                  ],
                  selected: {_isGroup},
                  onSelectionChanged: (values) => setState(() {
                    _isGroup = values.first;
                    _error = null;
                  }),
                ),
                const SizedBox(height: 12),
                if (_isGroup) ...[
                  TextField(
                    controller: _name,
                    maxLength: 64,
                    textInputAction: TextInputAction.next,
                    decoration: const InputDecoration(
                      labelText: 'Название группы',
                      hintText: 'Например, «Семья» или «Работа»',
                      prefixIcon: Icon(Icons.group_outlined),
                      isDense: true,
                      counterText: '',
                    ),
                  ),
                  const SizedBox(height: 12),
                  Text(
                    'Найдите участников по логину или телефону и отметьте '
                    'их. Можно создать группу и добавить людей позже — '
                    'кнопкой «Пригласить» в чате.',
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                  const SizedBox(height: 8),
                ] else
                  Text(
                    'Найдите собеседника по точному логину (@username) или '
                    'номеру телефона. Все пользователи скрыты из общего списка.',
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                const SizedBox(height: 8),
                TextField(
                  controller: _search,
                  onChanged: _onQueryChanged,
                  onSubmitted: (_) => _searchNow(),
                  textInputAction: TextInputAction.search,
                  decoration: const InputDecoration(
                    hintText: 'Логин (@username) или телефон',
                    prefixIcon: Icon(Icons.search),
                    isDense: true,
                  ),
                ),
                if (_isGroup && _selected.isNotEmpty) ...[
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final user in _selected.values)
                        InputChip(
                          label: Text(user.name),
                          avatar: Avatar(
                            name: user.name,
                            radius: 12,
                            imageUrl: avatarUrlFor(user.id, user.avatarFile),
                          ),
                          onDeleted: () => _toggle(user),
                        ),
                    ],
                  ),
                ],
                const SizedBox(height: 8),
                if (_error != null) ...[
                  Text(
                    _error!,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.error,
                    ),
                  ),
                  const SizedBox(height: 6),
                ],
                Expanded(child: _resultsView(theme, query, ready)),
                if (_isGroup) ...[
                  const SizedBox(height: 12),
                  FilledButton.icon(
                    onPressed: _busy ? null : _createGroup,
                    icon: _busy
                        ? const SizedBox(
                            width: 18,
                            height: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.group_add_outlined),
                    label: Text(
                      _selected.isEmpty
                          ? 'Создать группу'
                          : 'Создать группу (${_selected.length + 1})',
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _resultsView(ThemeData theme, String query, bool ready) {
    final hintStyle = theme.textTheme.bodyMedium?.copyWith(
      color: theme.colorScheme.onSurfaceVariant,
    );
    Widget hint(IconData icon, String text) => Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        spacing: 10,
        children: [
          Icon(icon, size: 40, color: theme.colorScheme.onSurfaceVariant),
          Text(text, textAlign: .center, style: hintStyle),
        ],
      ),
    );

    if (_busy && !_isGroup) {
      return const Center(child: CircularProgressIndicator());
    }
    if (query.isNotEmpty && !ready) {
      return hint(
        Icons.info_outline_rounded,
        'Введите логин целиком (минимум 4 символа) или полный номер '
        'телефона — поиск идёт только по точному совпадению.',
      );
    }
    if (_loading) {
      return const Center(child: CircularProgressIndicator());
    }
    if (_searched && _results.isEmpty) {
      return hint(
        Icons.person_search_outlined,
        'Никого не найдено. Проверьте логин или телефон.',
      );
    }
    if (_results.isEmpty) {
      return hint(
        Icons.lock_outline_rounded,
        'Введите логин или телефон, чтобы найти собеседника.',
      );
    }
    return ListView.builder(
      padding: EdgeInsets.zero,
      itemCount: _results.length,
      itemBuilder: (_, i) {
        final user = _results[i];
        final selected = _selected.containsKey(user.id);
        final subtitle = user.username.isNotEmpty
            ? '@${user.username}'
            : user.phone;
        return ListTile(
          contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
          onTap: () {
            if (_busy) return;
            if (_isGroup) {
              _toggle(user);
            } else {
              _openPersonal(user);
            }
          },
          leading: _isGroup
              ? Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Avatar(
                      name: user.name,
                      radius: 20,
                      imageUrl: avatarUrlFor(user.id, user.avatarFile),
                    ),
                    Checkbox(
                      value: selected,
                      onChanged: _busy ? null : (_) => _toggle(user),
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
          subtitle: subtitle.isEmpty
              ? null
              : Text(
                  subtitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: theme.colorScheme.onSurfaceVariant,
                  ),
                ),
        );
      },
    );
  }
}
