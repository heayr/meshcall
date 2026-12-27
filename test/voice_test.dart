import 'package:flutter_test/flutter_test.dart';
import 'package:pocketbase/pocketbase.dart';

import 'package:meshcall2/src/voice_provider.dart';

void main() {
  test('VoiceChannel.fromRecord читает поля записи', () {
    final record = RecordModel.fromJson({
      'id': 'ch1',
      'collectionId': 'pbc_710284031',
      'collectionName': 'voice_channels',
      'created': '2026-12-28 10:00:00.000Z',
      'chat': 'chat1',
      'name': 'Общий',
      'created_by': 'user1',
    });
    final channel = VoiceChannel.fromRecord(record);
    expect(channel.id, 'ch1');
    expect(channel.chatId, 'chat1');
    expect(channel.name, 'Общий');
    expect(channel.createdBy, 'user1');
    expect(channel.createdAt, isNotNull);
    expect(channel.createdAt!.isUtc, isTrue);
  });

  test('VoiceChannel.fromRecord переносит пустую дату', () {
    final record = RecordModel.fromJson({
      'id': 'ch2',
      'collectionId': 'pbc_710284031',
      'collectionName': 'voice_channels',
      'chat': 'chat1',
      'name': 'Тихий',
      'created_by': 'user2',
    });
    final channel = VoiceChannel.fromRecord(record);
    expect(channel.createdAt, isNull);
  });

  test('VoiceParticipant.fromRecord читает поля записи', () {
    final record = RecordModel.fromJson({
      'id': 'p1',
      'collectionId': 'pbc_710284032',
      'collectionName': 'voice_participants',
      'channel': 'ch1',
      'chat': 'chat1',
      'user': 'u2',
    });
    final p = VoiceParticipant.fromRecord(record);
    expect(p.id, 'p1');
    expect(p.channelId, 'ch1');
    expect(p.chatId, 'chat1');
    expect(p.userId, 'u2');
  });
}
