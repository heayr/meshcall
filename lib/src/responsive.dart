import 'package:flutter/widgets.dart';
import 'package:go_router/go_router.dart';

/// Порог «широкого» экрана: NavigationRail вместо нижней панели,
/// 2-панельные чаты (список + открытый чат).
const double kWideBreakpoint = 700;

bool isWide(BuildContext context) =>
    MediaQuery.sizeOf(context).width >= kWideBreakpoint;

/// Открыть чат: на широком экране — внутри вкладки /chats/:id (2-панель
/// с рельсом), на узком — поверх оболочки (/chat/:id, кнопка «назад»).
void openChatRoute(BuildContext context, String chatId) {
  if (isWide(context)) {
    context.go('/chats/$chatId');
  } else {
    context.push('/chat/$chatId');
  }
}
