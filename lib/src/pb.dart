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
