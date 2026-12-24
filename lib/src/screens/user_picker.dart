import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:permission_handler/permission_handler.dart';

import '../models.dart';
import '../auth_controller.dart';
import '../pb.dart';
import '../user_search.dart';
import '../widgets/avatar.dart';

/// Bottom-sheet: поиск и выбор пользователей по точному логину или телефону.
///
/// Общий список пользователей на сервере закрыт (приватность): результаты
/// появляются только после ввода точного логина (@username) или номера
/// телефона. При [phonebook] = true (Android) можно найти пользователей
/// по номерам из телефонной книги.
///
/// Одиночный режим: тап по строке вызывает [onPick], sheet закрывает
/// вызывающий код. Множественный режим ([multiSelect] = true): чекбоксы и
/// кнопка «Пригласить» внизу — [onPickMulti] со списком выбранных.
class UserPickerSheet extends ConsumerStatefulWidget {
  const UserPickerSheet({
    super.key,
    required this.title,
    this.onPick,
    this.onPickMulti,
    this.multiSelect = false,
    this.excludeIds = const <String>{},
    this.phonebook = false,
    this.confirmLabel = 'Пригласить',
  }) : assert(
         multiSelect ? onPickMulti != null : onPick != null,
         'UserPickerSheet: нужен onPick (одиночный выбор) '
         'или onPickMulti (множественный)',
       );

  final String title;

  /// Одиночный выбор: вызывается при тапе; sheet закрывает вызывающий код.
  final void Function(UserOption)? onPick;

  /// Множественный выбор: вызывается кнопкой «Пригласить».
  final void Function(List<UserOption>)? onPickMulti;

  final bool multiSelect;

  /// Id пользователей, скрытых из списка (уже в чате / уже контакт).
  final Set<String> excludeIds;

  /// Показать кнопку импорта из телефонной книги (Android).
  final bool phonebook;

  /// Подпись кнопки подтверждения в множественном режиме.
  final String confirmLabel;

  @override
  ConsumerState<UserPickerSheet> createState() => _UserPickerSheetState();
}

class _UserPickerSheetState extends ConsumerState<UserPickerSheet> {
  final _search = TextEditingController();
  final _selected = <String, UserOption>{};
  Timer? _debounce;
  List<UserOption> _results = const [];
  List<UserOption> _phonebookResults = const [];
  bool _loading = false;
  bool _phonebookBusy = false;
  bool _searched = false;
  String? _error;
  String? _phonebookMessage;

  @override
  void dispose() {
    _debounce?.cancel();
    _search.dispose();
    super.dispose();
  }

  void _onChanged(String value) {
    _debounce?.cancel();
    final q = value.trim();
    if (q.isEmpty) {
      setState(() {
        _results = const [];
        _searched = false;
        _error = null;
        _loading = false;
      });
      return;
    }
    setState(() {});
    if (!canSearchUsers(q)) {
      setState(() {
        _results = const [];
        _searched = false;
        _error = null;
        _loading = false;
      });
      return;
    }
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
        _results = [
          for (final u in users)
            if (!widget.excludeIds.contains(u.id)) u,
        ];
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

  Future<void> _importPhonebook() async {
    if (_phonebookBusy) return;
    setState(() {
      _phonebookBusy = true;
      _phonebookMessage = null;
    });
    try {
      final status = await Permission.contacts.request();
      if (!status.isGranted) {
        if (!mounted) return;
        setState(() {
          _phonebookBusy = false;
          _phonebookMessage = 'Нет доступа к контактам';
        });
        return;
      }
      final users = await findUsersFromPhonebook(ref.read(pocketBaseProvider));
      if (!mounted) return;
      final filtered = [
        for (final u in users)
          if (!widget.excludeIds.contains(u.id)) u,
      ];
      setState(() {
        _phonebookResults = filtered;
        _phonebookBusy = false;
        _phonebookMessage = filtered.isEmpty
            ? 'В телефонной книге не найдено пользователей Meshcall'
            : 'Найдено из телефонной книги: ${filtered.length}';
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _phonebookBusy = false;
        _phonebookMessage = 'Не удалось прочитать телефонную книгу';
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

  void _submitMulti() {
    if (_selected.isEmpty) return;
    final picked = _selected.values.toList();
    Navigator.of(context).pop();
    widget.onPickMulti!(picked);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final query = _search.text.trim();
    final ready = canSearchUsers(query);
    final showPhonebook = widget.phonebook && phonebookSupported;
    final height = MediaQuery.sizeOf(context).height * 0.8;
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
                        widget.title,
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
                const SizedBox(height: 4),
                TextField(
                  controller: _search,
                  autofocus: true,
                  onChanged: _onChanged,
                  onSubmitted: (_) => _searchNow(),
                  textInputAction: TextInputAction.search,
                  decoration: const InputDecoration(
                    hintText: 'Логин (@username) или телефон',
                    prefixIcon: Icon(Icons.search),
                    isDense: true,
                  ),
                ),
                if (showPhonebook) ...[
                  const SizedBox(height: 8),
                  OutlinedButton.icon(
                    onPressed: _phonebookBusy ? null : _importPhonebook,
                    icon: _phonebookBusy
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.contacts_outlined),
                    label: const Text('Найти из телефонной книги'),
                  ),
                ],
                const SizedBox(height: 8),
                Expanded(child: _body(theme, query, ready)),
                if (widget.multiSelect) ...[
                  const SizedBox(height: 12),
                  FilledButton(
                    onPressed: _selected.isEmpty ? null : _submitMulti,
                    child: Text('${widget.confirmLabel} (${_selected.length})'),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _body(ThemeData theme, String query, bool ready) {
    final hintStyle = theme.textTheme.bodyMedium?.copyWith(
      color: theme.colorScheme.onSurfaceVariant,
    );
    final children = <Widget>[];

    if (_phonebookBusy) {
      children.add(
        const Padding(
          padding: EdgeInsets.symmetric(vertical: 16),
          child: Center(child: CircularProgressIndicator()),
        ),
      );
    }
    if (_phonebookMessage != null) {
      children.add(
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 6),
          child: Text(_phonebookMessage!, style: hintStyle),
        ),
      );
    }
    if (_phonebookResults.isNotEmpty) {
      children.add(
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: Text(
            'Из телефонной книги',
            style: theme.textTheme.labelLarge?.copyWith(
              color: theme.colorScheme.primary,
            ),
          ),
        ),
      );
      children.addAll([for (final u in _phonebookResults) _tile(theme, u)]);
      children.add(const Divider(height: 16));
    }

    if (query.isEmpty) {
      if (_phonebookResults.isEmpty && !_phonebookBusy) {
        children.add(
          _hint(
            theme,
            Icons.lock_outline_rounded,
            'Все пользователи скрыты. Найдите собеседника по точному '
            'логину (@username) или номеру телефона.',
          ),
        );
      }
    } else if (!ready) {
      children.add(
        _hint(
          theme,
          Icons.info_outline_rounded,
          'Введите логин целиком (минимум 4 символа) или полный номер '
          'телефона — поиск идёт только по точному совпадению.',
        ),
      );
    } else if (_loading) {
      children.add(
        const Padding(
          padding: EdgeInsets.all(32),
          child: Center(child: CircularProgressIndicator()),
        ),
      );
    } else if (_error != null) {
      children.add(_hint(theme, Icons.cloud_off_rounded, _error!));
    } else if (_searched) {
      if (_results.isEmpty) {
        children.add(
          _hint(
            theme,
            Icons.person_search_outlined,
            'Никого не найдено. Проверьте логин или телефон.',
          ),
        );
      } else {
        children.addAll([for (final u in _results) _tile(theme, u)]);
      }
    }

    if (children.isEmpty && !widget.phonebook) {
      children.add(
        _hint(
          theme,
          Icons.lock_outline_rounded,
          'Найдите собеседника по точному логину или телефону.',
        ),
      );
    }

    if (children.isEmpty) {
      return const SizedBox.shrink();
    }
    return ListView(
      padding: EdgeInsets.zero,
      children: children,
    );
  }

  Widget _hint(ThemeData theme, IconData icon, String text) {
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        spacing: 12,
        children: [
          Icon(icon, size: 40, color: theme.colorScheme.onSurfaceVariant),
          Text(
            text,
            textAlign: .center,
            style: theme.textTheme.bodyMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }

  Widget _tile(ThemeData theme, UserOption user) {
    final selected = _selected.containsKey(user.id);
    final subtitle = user.username.isNotEmpty
        ? '@${user.username}'
        : user.phone;
    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
      onTap: widget.multiSelect
          ? () => _toggle(user)
          : () => widget.onPick!(user),
      leading: widget.multiSelect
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
                  onChanged: (_) => _toggle(user),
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
  }
}
