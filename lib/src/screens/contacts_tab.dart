import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../chats_provider.dart';
import '../contacts_provider.dart';
import '../censorship.dart';
import '../local_aliases.dart';
import '../models.dart';
import '../pb.dart';
import '../responsive.dart';
import '../widgets/avatar.dart';
import '../widgets/founder_badge.dart';
import 'user_picker.dart';

/// Вкладка «Контакты»: заголовок, поиск, список контактов, FAB «Добавить».
/// Тап по контакту — открыть (или создать) чат 1-на-1.
class ContactsTab extends ConsumerStatefulWidget {
  const ContactsTab({super.key});

  @override
  ConsumerState<ContactsTab> createState() => _ContactsTabState();
}

class _ContactsTabState extends ConsumerState<ContactsTab> {
  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final contactsAsync = ref.watch(contactsProvider);

    return Scaffold(
      body: SafeArea(
        child: Column(
          crossAxisAlignment: .stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
              child: Text('Контакты', style: theme.textTheme.headlineMedium),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: TextField(
                controller: _search,
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(
                  hintText: 'Поиск',
                  prefixIcon: Icon(Icons.search),
                  isDense: true,
                ),
              ),
            ),
            Expanded(
              child: contactsAsync.when(
                data: (contacts) => _list(context, theme, contacts),
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => _error(theme),
              ),
            ),
          ],
        ),
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _add,
        icon: const Icon(Icons.person_add_alt_rounded),
        label: const Text('Добавить'),
      ),
    );
  }

  /// FAB «Добавить»: поиск по точному логину/телефону или телефонной книге.
  void _add() {
    final context = this.context;
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => UserPickerSheet(
        title: 'Добавить контакт',
        phonebook: true,
        multiSelect: true,
        confirmLabel: 'Добавить',
        // Sheet закрывает сам UserPickerSheet (_submitMulti); повторный pop
        // здесь снял бы с навигатора всю оболочку — получался чёрный экран.
        onPickMulti: _addContacts,
      ),
    );
  }

  Future<void> _addContacts(List<UserOption> users) async {
    final messenger = ScaffoldMessenger.of(context);
    var added = 0;
    for (final user in users) {
      try {
        final before = ref.read(contactsProvider).value?.length ?? 0;
        await ref.read(contactsProvider.notifier).add(user);
        final after = ref.read(contactsProvider).value?.length ?? 0;
        if (after > before) added++;
      } catch (_) {
        // Продолжаем добавлять остальных; ниже сообщим, если не вышло.
      }
    }
    if (!mounted) return;
    messenger.showSnackBar(
      SnackBar(
        content: Text(
          added == 0
              ? 'Не удалось добавить контакты'
              : added == 1
              ? 'Контакт добавлен'
              : 'Добавлено контактов: $added',
        ),
      ),
    );
  }

  Widget _list(BuildContext context, ThemeData theme, List<Contact> contacts) {
    if (contacts.isEmpty) {
      return _empty(theme);
    }

    final query = _search.text.trim().toLowerCase();
    final visible = query.isEmpty
        ? contacts
        : contacts
              .where(
                (c) =>
                    c.name.toLowerCase().contains(query) ||
                    c.username.toLowerCase().contains(query) ||
                    c.phone.toLowerCase().contains(query),
              )
              .toList();

    if (visible.isEmpty) {
      return Center(
        child: Text(
          'Ничего не найдено',
          style: theme.textTheme.bodyMedium?.copyWith(
            color: theme.colorScheme.onSurfaceVariant,
          ),
        ),
      );
    }

    return ListView.separated(
      itemCount: visible.length,
      separatorBuilder: (_, _) => const Divider(height: 1, indent: 84),
      itemBuilder: (_, i) => _tile(context, theme, visible[i]),
    );
  }

  Widget _tile(BuildContext context, ThemeData theme, Contact contact) {
    final aliasesMap = ref.watch(localAliasesProvider);
    final displayName = aliasesMap[contact.userId] ?? contact.name;

    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      onTap: () => _openChat(contact),
      leading: Avatar(
        name: displayName,
        radius: 26,
        imageUrl: avatarUrlFor(contact.userId, contact.avatarFile),
      ),
      title: Row(
        children: [
          Flexible(
            child: Text(
              displayName,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.titleMedium?.copyWith(
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          // Галочка основателя видна всем — не только владельцу аккаунта.
          if (isFounderId(contact.userId)) ...[
            const SizedBox(width: 8),
            FounderBadge(),
          ],
        ],
      ),
      // Подзаголовок: логин, иначе телефон.
      subtitle: (contact.username.isNotEmpty || contact.phone.isNotEmpty)
          ? Text(
              contact.username.isNotEmpty ? contact.username : contact.phone,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.bodyMedium?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            )
          : null,
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(
            icon: const Icon(Icons.edit_outlined),
            tooltip: 'Переименовать (только для себя)',
            onPressed: () => _renameContact(context, contact),
          ),
          IconButton(
            icon: const Icon(Icons.delete_outline_rounded),
            tooltip: 'Удалить контакт',
            onPressed: () => _confirmRemove(contact),
          ),
        ],
      ),
    );
  }

  /// Тап по контакту: открыть существующий чат или создать новый.
  Future<void> _openChat(Contact contact) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final chatId = await ref
          .read(chatsProvider.notifier)
          .openChatWith(
            UserOption(
              id: contact.userId,
              name: contact.name,
              username: contact.username,
              phone: contact.phone,
            ),
          );
      if (!mounted) return;
      openChatRoute(context, chatId);
    } catch (_) {
      if (!mounted) return;
      messenger.showSnackBar(
        const SnackBar(content: Text('Не удалось открыть чат')),
      );
    }
  }

  /// Переименовать контакт (локально, только для себя).
  Future<void> _renameContact(BuildContext context, Contact contact) async {
    final aliasesNotifier = ref.read(localAliasesProvider.notifier);
    final currentAlias = aliasesNotifier.getAlias(contact.userId) ?? '';

    final controller = TextEditingController(text: currentAlias);
    String? errorText;
    
    final newName = await showDialog<String>(
      context: context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setState) => AlertDialog(
          title: const Text('Переименовать контакт'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'Оригинальное имя: ${contact.name}',
                style: Theme.of(dialogContext).textTheme.bodySmall,
              ),
              const SizedBox(height: 16),
              TextField(
                controller: controller,
                autofocus: true,
                decoration: InputDecoration(
                  labelText: 'Ваше имя для этого контакта',
                  helperText: 'Видно только вам. Оставтье пустым, чтобы сбросить.',
                  errorText: errorText,
                ),
                onChanged: (value) {
                  if (value.trim().isNotEmpty) {
                    final censorError = Censorship.validateName(value);
                    setState(() => errorText = censorError);
                  } else {
                    setState(() => errorText = null);
                  }
                },
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Отмена'),
            ),
            FilledButton(
              onPressed: errorText == null
                  ? () => Navigator.of(dialogContext).pop(controller.text.trim())
                  : null,
              child: const Text('Сохранить'),
            ),
          ],
        ),
      ),
    );

    if (newName == null) return; // Отмена.

    try {
      if (newName.isEmpty) {
        await aliasesNotifier.removeAlias(contact.userId);
      } else {
        await aliasesNotifier.setAlias(contact.userId, newName);
      }
      if (!context.mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            newName.isEmpty
                ? 'Псевдоним сброшен'
                : 'Контакт переименован (только для вас)',
          ),
        ),
      );
    } catch (_) {
      if (!context.mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось сохранить псевдоним')),
      );
    }
  }

  Future<void> _confirmRemove(Contact contact) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('Удалить контакт?'),
        content: Text('Чат с «${contact.name}» останется в списке чатов.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(false),
            child: const Text('Отмена'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(dialogContext).pop(true),
            child: const Text('Удалить'),
          ),
        ],
      ),
    );
    if (confirmed != true) return;
    try {
      await ref.read(contactsProvider.notifier).remove(contact);
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось удалить контакт')),
      );
    }
  }

  Widget _empty(ThemeData theme) {
    return Center(
      child: Column(
        mainAxisAlignment: .center,
        spacing: 12,
        children: [
          Icon(
            Icons.people_outline_rounded,
            size: 64,
            color: theme.colorScheme.onSurfaceVariant,
          ),
          Text(
            'Контактов пока нет',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          Text(
            'Нажмите «Добавить» и найдите собеседника по логину или телефону',
            textAlign: .center,
            style: theme.textTheme.bodyMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }

  Widget _error(ThemeData theme) {
    return Center(
      child: Column(
        mainAxisAlignment: .center,
        spacing: 12,
        children: [
          Icon(
            Icons.cloud_off_rounded,
            size: 64,
            color: theme.colorScheme.onSurfaceVariant,
          ),
          Text(
            'Не удалось загрузить контакты',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          FilledButton.tonal(
            onPressed: () => ref.invalidate(contactsProvider),
            child: const Text('Повторить'),
          ),
        ],
      ),
    );
  }
}
