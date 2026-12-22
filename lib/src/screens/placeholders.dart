import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

class ContactsTab extends ConsumerWidget {
  const ContactsTab({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return const _SoonTab(
      icon: Icons.people_outline_rounded,
      title: 'Контакты',
      hint: 'Список контактов появится следующим инкрементом.',
    );
  }
}

class CallsTab extends ConsumerWidget {
  const CallsTab({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return const _SoonTab(
      icon: Icons.call_outlined,
      title: 'Звонки',
      hint: 'История звонков появится после подключения LiveKit.',
    );
  }
}

class _SoonTab extends StatelessWidget {
  const _SoonTab({required this.icon, required this.title, required this.hint});

  final IconData icon;
  final String title;
  final String hint;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SafeArea(
      child: Column(
        crossAxisAlignment: .start,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
            child: Text(title, style: theme.textTheme.headlineMedium),
          ),
          Expanded(
            child: Center(
              child: Column(
                mainAxisAlignment: .center,
                spacing: 12,
                children: [
                  Icon(icon, size: 64, color: theme.colorScheme.onSurfaceVariant),
                  Text(
                    hint,
                    textAlign: .center,
                    style: theme.textTheme.bodyMedium?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}