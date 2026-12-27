import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../chats_provider.dart';
import '../local_aliases.dart';
import '../models.dart';
import '../pb.dart';
import '../responsive.dart';
import '../voice_provider.dart';
import '../widgets/avatar.dart';
import '../widgets/story_bar.dart';
import 'chat_screen.dart';
import 'new_chat_sheet.dart';

/// Вкладка «Чаты»: заголовок, поиск, список чатов, FAB «Новый чат».
/// Широкий экран (десктоп) — 2 панели: список + открытый чат [chatId].
class ChatsTab extends ConsumerStatefulWidget {
  const ChatsTab({super.key, this.chatId});

  /// Открытый чат в 2-панельном режиме (null — плейсхолдер «выберите чат»).
  final String? chatId;

  @override
  ConsumerState<ChatsTab> createState() => _ChatsTabState();
}

class _ChatsTabState extends ConsumerState<ChatsTab> {
  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    if (isWide(context)) {
      return Row(
        children: [
          SizedBox(width: 360, child: _listPane(theme)),
          const VerticalDivider(width: 1),
          Expanded(
            child: widget.chatId != null
                ? ChatScreen(chatId: widget.chatId!, showBack: false)
                : _selectPlaceholder(theme),
          ),
        ],
      );
    }

    return _listPane(theme);
  }

  /// Панель списка чатов (телефон — целиком; десктоп — левая панель).
  Widget _listPane(ThemeData theme) {
    final myId = ref.read(pocketBaseProvider).authStore.record?.id ?? '';
    final chatsAsync = ref.watch(chatsProvider);

    return Scaffold(
      body: SafeArea(
        child: Column(
          crossAxisAlignment: .stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
              child: Text('Чаты', style: theme.textTheme.headlineMedium),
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
            // Сторис-бар: кружки авторов + «+» для своей истории.
            const StoryBar(),
            Expanded(
              child: chatsAsync.when(
                data: (chats) => _list(context, theme, chats, myId),
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => _error(theme),
              ),
            ),
          ],
        ),
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _newChat,
        icon: const Icon(Icons.add_comment_rounded),
        label: const Text('Новый чат'),
      ),
    );
  }

  /// FAB «Новый чат»: личный чат 1-на-1 или группа (можно создать
  /// группу без участников и добавить их позже в чате).
  Future<void> _newChat() async {
    final chatId = await showModalBottomSheet<String>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const NewChatSheet(),
    );
    if (chatId == null || !mounted) return;
    openChatRoute(context, chatId);
  }

  Widget _list(
    BuildContext context,
    ThemeData theme,
    List<Chat> chats,
    String myId,
  ) {
    if (chats.isEmpty) {
      return _empty(theme);
    }

    final query = _search.text.trim().toLowerCase();
    final visible = query.isEmpty
        ? chats
        : chats.where((c) => c.title.toLowerCase().contains(query)).toList();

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
      itemBuilder: (_, i) => _tile(context, theme, visible[i], myId),
    );
  }

  Widget _tile(BuildContext context, ThemeData theme, Chat chat, String myId) {
    final preview = chat.lastMessage.isEmpty
        ? 'Нет сообщений'
        : (chat.lastSenderId == myId
              ? 'Вы: ${chat.lastMessage}'
              : chat.lastMessage);

    // Используем локальный псевдоним для 1-на-1 чатов
    final aliasesMap = ref.watch(localAliasesProvider);
    final displayTitle = !chat.isGroup && chat.otherId.isNotEmpty
        ? (aliasesMap[chat.otherId] ?? chat.title)
        : chat.title;

    final voiceCount = ref.watch(voiceActiveInChatProvider(chat.id));
    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      selected: widget.chatId == chat.id,
      onTap: () => openChatRoute(context, chat.id),
      leading: Stack(
        clipBehavior: Clip.none,
        children: [
          Avatar(
            name: displayTitle,
            radius: 26,
            imageUrl: avatarUrlFor(chat.otherId, chat.avatarFile),
          ),
          // Зелёный индикатор: в группе сейчас идёт голосовой эфир.
          if (voiceCount > 0)
            Positioned(
              right: -2,
              bottom: -2,
              child: Container(
                padding: const EdgeInsets.all(3),
                decoration: BoxDecoration(
                  color: const Color(0xFF2E7D32),
                  shape: BoxShape.circle,
                  border: Border.all(
                    color: theme.colorScheme.surface,
                    width: 2,
                  ),
                ),
                child: const Icon(
                  Icons.call_rounded,
                  size: 11,
                  color: Colors.white,
                ),
              ),
            ),
        ],
      ),
      title: Text(
        displayTitle,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: theme.textTheme.titleMedium?.copyWith(
          fontWeight: FontWeight.w600,
        ),
      ),
      subtitle: Text(
        preview,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: theme.textTheme.bodyMedium?.copyWith(
          color: theme.colorScheme.onSurfaceVariant,
        ),
      ),
      trailing: Text(
        formatChatTime(chat.updatedAt),
        style: theme.textTheme.bodySmall?.copyWith(
          color: theme.colorScheme.onSurfaceVariant,
        ),
      ),
    );
  }

  /// Плейсхолдер правой панели (десктоп, чат не выбран).
  Widget _selectPlaceholder(ThemeData theme) {
    return Center(
      child: Column(
        mainAxisAlignment: .center,
        spacing: 12,
        children: [
          Icon(
            Icons.forum_outlined,
            size: 64,
            color: theme.colorScheme.onSurfaceVariant,
          ),
          Text(
            'Выберите чат',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }

  Widget _empty(ThemeData theme) {
    return Center(
      child: Column(
        mainAxisAlignment: .center,
        spacing: 12,
        children: [
          Icon(
            Icons.forum_outlined,
            size: 64,
            color: theme.colorScheme.onSurfaceVariant,
          ),
          Text(
            'Чатов пока нет',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          Text(
            'Нажмите «Новый чат», чтобы начать',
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
            'Не удалось загрузить чаты',
            style: theme.textTheme.titleMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          FilledButton.tonal(
            onPressed: () => ref.invalidate(chatsProvider),
            child: const Text('Повторить'),
          ),
        ],
      ),
    );
  }
}
