import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pocketbase/pocketbase.dart';

import '../auth_controller.dart';
import '../models.dart';
import '../pb.dart';
import '../stories_provider.dart';
import '../widgets/avatar.dart';

/// Полноэкранный просмотр историй (Telegram-стиль): затемнение,
/// PageView с автопереключением ~5 сек, тап по краям — назад/вперёд,
/// тап по центру — пауза, свайп вниз — выход.
///
/// Порядок: сначала истории автора, с которого открыли, затем остальные.
class StoryViewer extends ConsumerStatefulWidget {
  const StoryViewer({super.key, required this.authorId});

  final String authorId;

  @override
  ConsumerState<StoryViewer> createState() => _StoryViewerState();
}

class _StoryViewerState extends ConsumerState<StoryViewer> {
  final _controller = PageController();
  Timer? _timer;
  int _index = 0;
  bool _paused = false;

  @override
  void initState() {
    super.initState();
    _startAutoAdvance();
    // Первая история считается просмотренной сразу при открытии.
    Future.microtask(() {
      final flat = _flat();
      if (flat.isNotEmpty) {
        ref.read(storiesProvider.notifier).markSeen(flat.first.id);
      }
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    _controller.dispose();
    super.dispose();
  }

  void _startAutoAdvance() {
    _timer?.cancel();
    _timer = Timer.periodic(const Duration(seconds: 5), (_) {
      if (_paused || !mounted) return;
      final total = _flat().length;
      if (_index + 1 >= total) {
        Navigator.of(context).pop();
        return;
      }
      _controller.nextPage(
        duration: const Duration(milliseconds: 250),
        curve: Curves.easeInOut,
      );
    });
  }

  /// Плоский список: истории автора + остальные по порядку.
  List<Story> _flat() {
    final groups = ref.read(storiesProvider).value ?? const <StoryGroup>[];
    final flat = <Story>[];
    final authorIdx = groups.indexWhere((g) => g.author.id == widget.authorId);
    if (authorIdx < 0) return flat;
    flat.addAll(groups[authorIdx].stories);
    for (var i = 0; i < groups.length; i++) {
      if (i == authorIdx) continue;
      flat.addAll(groups[i].stories);
    }
    return flat;
  }

  void _goTo(int i) {
    setState(() => _index = i);
    _controller.animateToPage(
      i,
      duration: const Duration(milliseconds: 250),
      curve: Curves.easeInOut,
    );
  }

  /// Удалить историю (своя): подтвердить, удалить, сдвинуть список.
  Future<void> _delete(List<Story> flat, int i) async {
    final story = flat[i];
    final ok = await showDialog<bool>(
          context: context,
          builder: (ctx) => AlertDialog(
            title: const Text('Удалить сторис?'),
            content: const Text('История исчезнет у всех.'),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(false),
                child: const Text('Отмена'),
              ),
              FilledButton(
                onPressed: () => Navigator.of(ctx).pop(true),
                child: const Text('Удалить'),
              ),
            ],
          ),
        ) ??
        false;
    if (!ok || !mounted) return;

    final removed = await ref.read(storiesProvider.notifier).deleteStory(
      story.id,
    );
    if (!removed || !mounted) return;

    // Остальные истории пересчитываются по realtime-событию delete;
    // закрываем viewer, если это была последняя история.
    final left = _flat();
    if (left.isEmpty) {
      Navigator.of(context).pop();
      return;
    }
    final next = i.clamp(0, left.length - 1);
    setState(() => _index = next);
    _controller.animateToPage(
      next,
      duration: const Duration(milliseconds: 250),
      curve: Curves.easeInOut,
    );
  }

  @override
  Widget build(BuildContext context) {
    final flat = _flat();
    final pb = ref.watch(pocketBaseProvider);
    final groups = ref.watch(storiesProvider).value ?? const <StoryGroup>[];

    if (flat.isEmpty) {
      return const Scaffold(
        backgroundColor: Colors.black,
        body: Center(child: CircularProgressIndicator()),
      );
    }

    final clamped = _index.clamp(0, flat.length - 1);

    // Карта authorId → StoryAuthor (для подписи на страницах).
    final authors = <String, StoryAuthor>{
      for (final g in groups) g.author.id: g.author,
    };

    // Своя ли история (кнопка удаления показывается только автору).
    final myId = ref.watch(authControllerProvider).id;

    return Scaffold(
      backgroundColor: Colors.black,
      body: GestureDetector(
        onVerticalDragEnd: (d) {
          if (d.primaryVelocity != null && d.primaryVelocity! > 200) {
            Navigator.of(context).pop();
          }
        },
        onTapDown: (d) {
          final w = MediaQuery.sizeOf(context).width;
          if (d.globalPosition.dx < w * 0.3) {
            if (clamped > 0) {
              _goTo(clamped - 1);
            } else {
              Navigator.of(context).pop();
            }
          } else if (d.globalPosition.dx > w * 0.7) {
            if (clamped + 1 < flat.length) {
              _goTo(clamped + 1);
            } else {
              Navigator.of(context).pop();
            }
          } else {
            setState(() => _paused = !_paused);
          }
        },
        child: PageView.builder(
          controller: _controller,
          itemCount: flat.length,
          onPageChanged: (i) {
            setState(() => _index = i);
            ref.read(storiesProvider.notifier).markSeen(flat[i].id);
          },
          itemBuilder: (_, i) {
            final story = flat[i];
            final author = authors[story.authorId] ??
                StoryAuthor(id: story.authorId);
            return _StoryPage(
              story: story,
              author: author,
              pb: pb,
              index: i,
              total: flat.length,
              isOwn: story.authorId == myId,
              onDelete: () => _delete(flat, i),
            );
          },
        ),
      ),
    );
  }
}

/// Одна история: аватар + имя + время сверху, фото, счётчик внизу.
class _StoryPage extends StatelessWidget {
  const _StoryPage({
    required this.story,
    required this.author,
    required this.pb,
    required this.index,
    required this.total,
    required this.isOwn,
    required this.onDelete,
  });

  final Story story;
  final StoryAuthor author;
  final PocketBase pb;
  final int index;
  final int total;
  final bool isOwn;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Stack(
      fit: StackFit.expand,
      children: [
        // Фото истории (или плейсхолдер).
        if (story.file.isNotEmpty)
          Image.network(
            storyFileUrl(pb, story.id, story.file),
            fit: BoxFit.contain,
            errorBuilder: (_, _, _) => const Center(
              child: Icon(Icons.broken_image_outlined,
                  color: Colors.white24, size: 48),
            ),
          )
        else
          const Center(
            child: Icon(Icons.image_outlined,
                color: Colors.white24, size: 48),
          ),
        // Верхняя панель: аватар, имя, время.
        Positioned(
          top: 0,
          left: 0,
          right: 0,
          child: SafeArea(
            child: Padding(
              padding:
                  const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
              child: Row(
                spacing: 10,
                children: [
                  Avatar(
                    name: author.name,
                    radius: 18,
                    imageUrl: author.avatarUrl,
                  ),
                  Expanded(
                    child: Text(
                      author.name,
                      style: theme.textTheme.titleSmall?.copyWith(
                        color: Colors.white,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  // Своя история — кнопка удаления.
                  if (isOwn)
                    IconButton(
                      onPressed: onDelete,
                      icon: const Icon(Icons.delete_outline_rounded),
                      color: Colors.white70,
                      tooltip: 'Удалить',
                    ),
                  Text(
                    _timeAgo(story.created),
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: Colors.white70,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
        // Счётчик внизу.
        Positioned(
          bottom: 0,
          left: 0,
          right: 0,
          child: SafeArea(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Center(
                child: Text(
                  '${index + 1} / $total',
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: Colors.white70,
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  String _timeAgo(DateTime created) {
    final d = DateTime.now().difference(created);
    if (d.inMinutes < 1) return 'только что';
    if (d.inMinutes < 60) return '${d.inMinutes} мин';
    if (d.inHours < 24) return '${d.inHours} ч';
    return '${d.inDays} д';
  }
}
