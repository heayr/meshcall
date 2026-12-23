import 'package:pocketbase/pocketbase.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Базовый URL PocketBase на VPS (роут Traefik `/pb` c StripPrefix).
const String kPocketBaseUrl = 'https://ms.nologs.website/pb';

/// URL голосового файла для воспроизведения.
///
/// audioplayers/gstreamer не умеют отправлять Authorization-заголовок,
/// поэтому передаём токен параметром `?token=` (доступ к файлу governed
/// правилами view записи сообщения).
String voiceFileUrl(PocketBase pb, String recordId, String fileName) =>
    '$kPocketBaseUrl/api/files/messages/$recordId/$fileName'
    '?token=${pb.authStore.token}';

/// URL файла пользователя (аватар). Аватар виден всем, поэтому без токена.
String userFileUrl(String userId, String fileName) =>
    '$kPocketBaseUrl/api/files/_pb_users_auth_/$userId/$fileName';

/// URL аватара или null (нет файла — показываем инициалы).
String? avatarUrlFor(String userId, String fileName) =>
    fileName.isEmpty ? null : userFileUrl(userId, fileName);

/// URL файла истории (сторис). Файлы историй видны всем авторизованным —
/// для ImageViewer нужен токен в query (как у голосовых).
String storyFileUrl(PocketBase pb, String storyId, String fileName) =>
    '$kPocketBaseUrl/api/files/stories/$storyId/$fileName'
    '?token=${pb.authStore.token}';

/// Создаёт клиент PocketBase с сохранением сессии в SharedPreferences.
Future<PocketBase> createPocketBase() async {
  final prefs = await SharedPreferences.getInstance();
  final store = AsyncAuthStore(
    save: (String data) async => prefs.setString('pb_auth', data),
    clear: () async => prefs.remove('pb_auth'),
    initial: prefs.getString('pb_auth'),
  );
  return PocketBase(kPocketBaseUrl, authStore: store);
}
