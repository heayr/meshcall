import 'package:material_ui/material_ui.dart';

import '../palette.dart';

/// Круглый аватар с инициалами; цвет — из палитры Meshcall по имени.
class Avatar extends StatelessWidget {
  const Avatar({super.key, required this.name, this.radius = 24});

  final String name;
  final double radius;

  @override
  Widget build(BuildContext context) {
    final palette = kAvatarPalette[avatarIndexFor(name)];
    return CircleAvatar(
      radius: radius,
      backgroundColor: palette.bg,
      child: Text(
        initialsFor(name),
        style: TextStyle(
          color: palette.fg,
          fontSize: radius * 0.78,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}
