import 'package:material_ui/material_ui.dart';

import '../palette.dart';

/// Круглый аватар: фото по URL либо инициалы (цвет — из палитры Meshcall).
///
/// При загрузке/ошибке сети показывается инициалы-заглушка.
/// [ring] — цветное кольцо вокруг (для сторис: цветное = не видно,
/// серое = просмотрено).
class Avatar extends StatelessWidget {
  const Avatar({
    super.key,
    required this.name,
    this.imageUrl,
    this.radius = 24,
    this.ring,
  });

  final String name;

  /// URL картинки; null/'' — только инициалы.
  final String? imageUrl;
  final double radius;

  /// Цвет кольца (null — без кольца).
  final Color? ring;

  @override
  Widget build(BuildContext context) {
    final palette = kAvatarPalette[avatarIndexFor(name)];
    final initials = Text(
      initialsFor(name),
      style: TextStyle(
        color: palette.fg,
        fontSize: radius * 0.78,
        fontWeight: FontWeight.w600,
      ),
    );

    Widget avatar;
    if (imageUrl == null || imageUrl!.isEmpty) {
      avatar = CircleAvatar(
        radius: radius,
        backgroundColor: palette.bg,
        child: initials,
      );
    } else {
      avatar = CircleAvatar(
        radius: radius,
        backgroundColor: palette.bg,
        // foregroundImage: пока грузится и при ошибке виден child (инициалы).
        foregroundImage: NetworkImage(imageUrl!),
        child: initials,
      );
    }

    if (ring == null) return avatar;
    return Container(
      padding: const EdgeInsets.all(2),
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        border: Border.all(color: ring!, width: 2),
      ),
      child: avatar,
    );
  }
}
