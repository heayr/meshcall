import 'dart:async';
import 'dart:io' show File;
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:http/http.dart' as http;
import 'package:image_picker/image_picker.dart';
import 'package:pocketbase/pocketbase.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'auth_controller.dart';
import 'models.dart';
import 'widgets/stories_viewer.dart';

/// Сторис, живущие 24 часа («как в Telegram»).
///
/// Сгруппированы по авторам: свой кружок первый, чужие — по свежести.
/// Realtime: подписка на `stories/*`; сервер фильтрует по ListRule.
final storiesProvider =
    AsyncNotifierProvider<StoriesNotifier, List<StoryGroup>>(StoriesNotifier.new);

/// Id просмотренных сторис (SharedPreferences, в кэш БД не пишем).
const _kSeenStories = 'stories_seen';

/// Тик списка просмотренного: сторис-бар перерисовывает кольца по нему.
class SeenTick extends Notifier<int> {
  @override
  int build() => 0;
  void bump() => state++;
}

final seenTickProvider = NotifierProvider<SeenTick, int>(SeenTick.new);

class StoriesNotifier extends AsyncNotifier<List<StoryGroup>> {
  PocketBase get _pb => ref.read(pocketBaseProvider);

  UnsubscribeFunc? _unsubscribe;
  Set<String> _seen = <String>{};

  @override
  Future<List<StoryGroup>> build() async {
    final auth = ref.watch(authControllerProvider);
    if (auth.status != AuthStatus.active) {
      return const <StoryGroup>[];
    }

    final prefs = await SharedPreferences.getInstance();
    _seen = prefs.getStringList(_kSeenStories)?.toSet() ?? <String>{};

    final list = await _load();

    _unsubscribe?.call();
    _unsubscribe = await _pb.collection('stories').subscribe(
      '*',
      (_) async {
        // Сторис мало — при любом событии просто перезагружаем список.
        try {
          state = AsyncData(await _load());
        } catch (_) {
          // Сеть могла отвалиться — оставляем прошлое состояние.
        }
      },
    );

    ref.onDispose(() {
      _unsubscribe?.call();
      _unsubscribe = null;
    });

    return list;
  }

  Future<List<StoryGroup>> _load() async {
    final records = await _pb.collection('stories').getList(
      page: 1,
      perPage: 200,
      sort: '-created',
      expand: 'author',
    );

    // Группировка по авторам; данные автора — из expand.
    final groups = <String, StoryGroup>{};
    for (final r in records.items) {
      final story = Story.fromRecord(r);
      final expand = r.data['expand'];
      var author = StoryAuthor(id: story.authorId);
      if (expand is Map && expand['author'] is Map) {
        author = StoryAuthor.fromRecord(
          RecordModel.fromJson(Map<String, dynamic>.from(expand['author'] as Map)),
        );
      }
      final group = groups[story.authorId];
      if (group == null) {
        groups[story.authorId] = StoryGroup(author: author, stories: [story]);
      } else {
        group.stories.add(story);
      }
    }
    for (final group in groups.values) {
      group.stories.sort((a, b) => a.created.compareTo(b.created));
    }

    final myId = ref.read(authControllerProvider).id;
    final result = groups.values.toList();
    // Свой кружок первым; остальные — по свежести последней сторис.
    result.sort((a, b) {
      if (a.author.id == myId) return -1;
      if (b.author.id == myId) return 1;
      return b.latest.created.compareTo(a.latest.created);
    });
    return result;
  }

  /// Все id сторис в группах (для «просмотрено»).
  Set<String> seenIds() => _seen;

  /// Удалить свою сторис. Возвращает true при успехе. Список обновится
  /// автоматически по realtime-событию delete.
  Future<bool> deleteStory(String storyId) async {
    try {
      await _pb.collection('stories').delete(storyId);
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Отметить сторис просмотренной (персистентно).
  Future<void> markSeen(String storyId) async {
    if (_seen.add(storyId)) {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setStringList(_kSeenStories, _seen.toList());
      ref.read(seenTickProvider.notifier).state++;
    }
  }

  /// Публикация сторис: выбор изображения → загрузка в PB.
  /// Возвращает true при успехе; на desktop Linux (image_picker не
  /// поддерживается) — бросает исключение, вызывающий показывает snackbar.
  Future<bool> publish({required ImageSource source}) async {
    final picked = await ImagePicker().pickImage(
      source: source,
      maxWidth: 1280,
      maxHeight: 1280,
      imageQuality: 85,
    );
    if (picked == null) return false;

    final auth = ref.read(authControllerProvider);
    // Web: picked.path — blob URL, читаем через http; native — файл.
    final Uint8List bytes;
    if (kIsWeb) {
      final resp = await http.get(Uri.parse(picked.path));
      if (resp.statusCode != 200) return false;
      bytes = resp.bodyBytes;
    } else {
      bytes = await File(picked.path).readAsBytes();
    }
    await _pb.collection('stories').create(
      body: {'author': auth.id},
      files: [
        http.MultipartFile.fromBytes('file', bytes, filename: 'story.jpg'),
      ],
    );
    return true;
  }
}

/// Bottom-sheet выбора источника сторис (галерея/камера). На desktop
/// Linux image_picker не работает — показываем вежливое сообщение.
Future<void> showStoryUploadSheet(BuildContext context, WidgetRef ref) async {
  final source = await showModalBottomSheet<ImageSource>(
    context: context,
    builder: (ctx) => SafeArea(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(
            leading: const Icon(Icons.photo_library_outlined),
            title: const Text('Выбрать из галереи'),
            onTap: () => Navigator.of(ctx).pop(ImageSource.gallery),
          ),
          ListTile(
            leading: const Icon(Icons.photo_camera_outlined),
            title: const Text('Снять на камеру'),
            onTap: () => Navigator.of(ctx).pop(ImageSource.camera),
          ),
        ],
      ),
    ),
  );
  if (source == null) return;

  try {
    final ok = await ref.read(storiesProvider.notifier).publish(source: source);
    if (!context.mounted) return;
    if (ok) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Сторис опубликована')),
      );
    }
  } catch (_) {
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Выбор изображений недоступен на этом устройстве'),
      ),
    );
  }
}

/// Открыть просмотрщик историй автора.
Future<void> showStoryViewer(BuildContext context, String authorId) {
  return Navigator.of(context).push(
    MaterialPageRoute<void>(builder: (_) => StoryViewer(authorId: authorId)),
  );
}
