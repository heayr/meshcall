import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../auth_controller.dart';
import '../calls_provider.dart';
import '../chats_provider.dart';
import '../models.dart';
import '../widgets/avatar.dart';

/// Экран чата: сообщения (свои справа), поле ввода, отправка.
/// ListView(reverse: true) — новые сообщения автоматически у низа.
/// [showBack]: true — полноэкранный режим (телефон, кнопка «назад»);
/// false — правая панель 2-панельного десктоп-режима.
class ChatScreen extends ConsumerStatefulWidget {
  const ChatScreen({super.key, required this.chatId, this.showBack = true});

  final String chatId;
  final bool showBack;

  @override
  ConsumerState<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends ConsumerState<ChatScreen> {
  final _input = TextEditingController();
  bool _hasText = false;

  @override
  void dispose() {
    _input.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final text = _input.text.trim();
    if (text.isEmpty) return;
    _input.clear();
    setState(() => _hasText = false);
    try {
      await ref.read(messagesProvider(widget.chatId).notifier).send(text);
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Не удалось отправить сообщение')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final myId = ref.read(pocketBaseProvider).authStore.record?.id ?? '';

    final chats = ref.watch(chatsProvider).value ?? const <Chat>[];
    Chat? chat;
    for (final c in chats) {
      if (c.id == widget.chatId) {
        chat = c;
        break;
      }
    }
    final messagesAsync = ref.watch(messagesProvider(widget.chatId));

    // Собеседник для звонка: первый участник чата, кроме себя.
    String? calleeId;
    if (chat != null) {
      for (final id in chat.memberIds) {
        if (id != myId) {
          calleeId = id;
          break;
        }
      }
    }

    return Scaffold(
      // На Android 15 окно не ресайзится под клавиатуру; панель ввода
      // поднимаем вручную (см. _inputBar), поэтому авто-резайз отключаем.
      resizeToAvoidBottomInset: false,
      appBar: AppBar(
        // В 2-панельном режиме (showBack=false) авто-«назад» тоже убираем.
        automaticallyImplyLeading: widget.showBack,
        leading: widget.showBack
            ? IconButton(
                icon: const Icon(Icons.arrow_back_rounded),
                onPressed: () => context.pop(),
              )
            : null,
        actions: [
          IconButton(
            icon: const Icon(Icons.call_rounded),
            tooltip: 'Позвонить',
            onPressed: calleeId == null
                ? null
                : () {
                    final messenger = ScaffoldMessenger.of(context);
                    context.push('/call/${widget.chatId}');
                    ref
                        .read(callsProvider.notifier)
                        .startCall(widget.chatId, calleeId!)
                        .catchError((_) {
                          messenger.showSnackBar(
                            const SnackBar(
                              content: Text('Не удалось начать звонок'),
                            ),
                          );
                        });
                  },
          ),
        ],
        title: Row(
          children: [
            if (chat != null) ...[
              Avatar(name: chat.title, radius: 18),
              const SizedBox(width: 12),
            ],
            Expanded(
              child: Text(
                chat?.title ?? '…',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleMedium,
              ),
            ),
          ],
        ),
      ),
      body: SafeArea(
        child: messagesAsync.when(
          data: (messages) {
            if (messages.isEmpty) {
              return Center(
                child: Text(
                  'Сообщений пока нет',
                  style: theme.textTheme.bodyMedium?.copyWith(
                    color: theme.colorScheme.onSurfaceVariant,
                  ),
                ),
              );
            }
            return ListView.builder(
              reverse: true,
              padding: const EdgeInsets.fromLTRB(12, 12, 12, 8),
              itemCount: messages.length,
              itemBuilder: (_, i) {
                final message = messages[messages.length - 1 - i];
                return _bubble(context, message, message.authorId == myId);
              },
            );
          },
          loading: () => const Center(child: CircularProgressIndicator()),
          error: (e, _) => Center(
            child: Text(
              'Не удалось загрузить сообщения',
              style: theme.textTheme.bodyMedium?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
        ),
      ),
      bottomNavigationBar: _inputBar(theme),
    );
  }

  /// Пузырь сообщения: свои — справа (primary), чужие — слева.
  Widget _bubble(BuildContext context, Message message, bool mine) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    const radius = 18.0;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: Container(
        constraints: BoxConstraints(
          maxWidth: MediaQuery.of(context).size.width * 0.72,
        ),
        margin: const EdgeInsets.symmetric(vertical: 4),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 9),
        decoration: BoxDecoration(
          color: mine ? scheme.primary : scheme.surfaceContainerHighest,
          borderRadius: BorderRadius.only(
            topLeft: const Radius.circular(radius),
            topRight: const Radius.circular(radius),
            bottomLeft: Radius.circular(mine ? radius : 6),
            bottomRight: Radius.circular(mine ? 6 : radius),
          ),
        ),
        child: Column(
          crossAxisAlignment: mine
              ? CrossAxisAlignment.end
              : CrossAxisAlignment.start,
          children: [
            Text(
              message.text,
              style: theme.textTheme.bodyLarge?.copyWith(
                color: mine ? scheme.onPrimary : scheme.onSurface,
              ),
            ),
            const SizedBox(height: 2),
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  formatMessageTime(message.createdAt),
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: mine
                        ? scheme.onPrimary.withValues(alpha: 0.7)
                        : scheme.onSurfaceVariant,
                  ),
                ),
                if (mine) ...[
                  const SizedBox(width: 4),
                  // ✓ — доставлено, ✓✓ — прочитано собеседником.
                  Icon(
                    message.read ? Icons.done_all : Icons.done,
                    size: 15,
                    color: scheme.onPrimary.withValues(alpha: 0.7),
                  ),
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }

  /// Поле ввода: до 5 строк; без текста — микрофон (голосовые — следующим инкрементом).
  Widget _inputBar(ThemeData theme) {
    final scheme = theme.colorScheme;
    // Клавиатура не ресайзит окно — поднимаем панель на её высоту.
    final keyboard = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: keyboard),
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
        decoration: BoxDecoration(
          color: scheme.surface,
          border: Border(top: BorderSide(color: scheme.outlineVariant)),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Expanded(
              child: TextField(
                controller: _input,
                minLines: 1,
                maxLines: 5,
                textInputAction: TextInputAction.send,
                onSubmitted: (_) => _send(),
                onChanged: (value) {
                  final has = value.trim().isNotEmpty;
                  if (has != _hasText) setState(() => _hasText = has);
                },
                decoration: const InputDecoration(
                  hintText: 'Сообщение',
                  isDense: true,
                ),
              ),
            ),
            const SizedBox(width: 8),
            if (_hasText)
              IconButton(
                icon: const Icon(Icons.send_rounded),
                onPressed: _send,
                tooltip: 'Отправить',
              )
            else
              IconButton(
                icon: const Icon(Icons.mic_rounded),
                // Удержание = голосовое — следующим инкрементом.
                onPressed: null,
                tooltip: 'Голосовое сообщение',
              ),
          ],
        ),
      ),
    );
  }
}
