import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../stories_provider.dart';
import '../widgets/avatar.dart';

/// Сторис-бар вверху «Чатов»: кружки авторов. Своя группа первая;
/// невиданные — цветное кольцо, видимые — серое. Плюс кружок «+» (своя
/// история, если ещё нет) — загрузка фото.
class StoryBar extends ConsumerWidget {
  const StoryBar({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final async = ref.watch(storiesProvider);
    ref.watch(seenTickProvider); // кольца «видено/нет»
    final theme = Theme.of(context);

    return async.when(
      loading: () => const SizedBox(height: 96),
      error: (_, _) => const SizedBox.shrink(),
      data: (groups) => SizedBox(
        height: 104,
        child: ListView.separated(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          itemCount: groups.length + 1,
          separatorBuilder: (_, _) => const SizedBox(width: 10),
          itemBuilder: (_, i) {
            if (i == groups.length) {
              // Кружок «+» (своя история, если ещё нет).
              return _AddStoryCircle(
                key: const ValueKey('add-story'),
                onTap: () => showStoryUploadSheet(context, ref),
              );
            }
            final g = groups[i];
            final seen = ref.read(storiesProvider.notifier).seenIds();
            final unseen = g.stories.any((s) => !seen.contains(s.id));
            return _StoryCircle(
              key: ValueKey(g.author.id),
              group: g,
              unseen: unseen,
              ringColor: theme.colorScheme.primary,
            );
          },
        ),
      ),
    );
  }
}

/// Кружок истории автора (кольцо + аватар). Тап открывает просмотрщик.
class _StoryCircle extends StatelessWidget {
  const _StoryCircle({
    super.key,
    required this.group,
    required this.unseen,
    required this.ringColor,
  });

  final StoryGroup group;
  final bool unseen;
  final Color ringColor;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: () => showStoryViewer(context, group.author.id),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Avatar(
              name: group.author.name,
              radius: 30,
              imageUrl: group.author.avatarUrl,
              ring: unseen ? ringColor : Colors.grey,
            ),
            const SizedBox(height: 4),
            SizedBox(
              width: 64,
              child: Text(
                group.author.name,
                textAlign: TextAlign.center,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Кружок «+» для своей истории (если истории ещё нет) или «обновить».
class _AddStoryCircle extends StatelessWidget {
  const _AddStoryCircle({super.key, required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 60,
              height: 60,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: theme.colorScheme.primaryContainer,
              ),
              child: Icon(
                Icons.add_a_photo_outlined,
                color: theme.colorScheme.onPrimaryContainer,
              ),
            ),
            const SizedBox(height: 4),
            Text(
              'Сторис',
              style: theme.textTheme.bodySmall,
            ),
          ],
        ),
      ),
    );
  }
}
