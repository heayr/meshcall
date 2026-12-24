import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pocketbase/pocketbase.dart';

import 'package:meshcall2/main.dart';
import 'package:meshcall2/src/auth_controller.dart';
import 'package:meshcall2/src/pb.dart';

void main() {
  testWidgets('Без сессии открывается экран входа', (tester) async {
    // In-memory auth store: сессии нет, сети не касается.
    final pb = PocketBase(kPocketBaseUrl);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [pocketBaseProvider.overrideWithValue(pb)],
        child: const MeshcallApp(),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Meshcall'), findsOneWidget);
    expect(find.text('Войдите в свой аккаунт'), findsOneWidget);
    expect(find.text('Войти'), findsOneWidget);
  });

  testWidgets('Ссылка «Создать» ведёт на экран регистрации', (tester) async {
    final pb = PocketBase(kPocketBaseUrl);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [pocketBaseProvider.overrideWithValue(pb)],
        child: const MeshcallApp(),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.text('Нет аккаунта? Создать'));
    await tester.pumpAndSettle();

    expect(find.text('Создать аккаунт'), findsOneWidget);
    // Форма длиннее тестового экрана — прокручиваем до кнопки.
    await tester.scrollUntilVisible(
      find.text('Зарегистрироваться'),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    expect(find.text('Зарегистрироваться'), findsOneWidget);
  });
}
