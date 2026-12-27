/// Цензура имён и никнеймов.
///
/// Запрещённые слова/фразы, которые могут запутать пользователей:
/// - Государственные институты (Правительство, МВД, Полиция...)
/// - Сервисы (Госуслуги, Росмониторинг...)
/// - Аббревиатуры и сокращения
class Censorship {
  /// Запрещённые слова (lowercase для сравнения).
  static const Set<String> _forbidden = {
    // Государственные институты
    'правительство',
    'мвд',
    'mvd',
    'милиция',
    'полиция',
    'полиie',
    'армия',
    'army',
    'фсб',
    'fsb',
    '/fsb/',
    'сбу',
    'госуслуги',
    'росмониторинг',
    'налог',
    'налоги',
    'фнс',
    'таможня',
    'пограничник',
    'пограничная служба',
    'спасатель',
    'мчс',
    'росгвардия',
    'гвардия',
    'президент',
    'administration',
    'government',
    'police',
    'military',
    // Организации/компании (могут запутать)
    'оао',
    'зао',
    'пао',
    'ип',
    'ооо',
    'ao',
    'ooo',
    'oao',
    'zao',
    // Системные/технические (не для людей)
    'admin',
    'administrator',
    'админ',
    'администратор',
    'system',
    'система',
    'root',
    'superuser',
    'бот',
    'bot',
    'robot',
    'робот',
    'автоответчик',
    'autoresponder',
    // Временные/тестовые
    'test',
    'тест',
    'temp',
    'временный',
    'guest',
    'гость',
    'anonymous',
    'аноним',
  };

  /// Проверить, содержит ли строка запрещённое слово.
  static bool isForbidden(String text) {
    final lower = text.toLowerCase().trim();
    for (final word in _forbidden) {
      if (lower.contains(word)) return true;
    }
    return false;
  }

  /// Получить сообщение об ошибке, если имя запрещено.
  static String? validateName(String? name) {
    if (name == null || name.trim().isEmpty) return null;
    if (isForbidden(name)) {
      return 'Это имя содержит запрещённое слово';
    }
    return null;
  }

  /// Проверить, разрешено ли имя для регистрации.
  static bool isAllowedForRegistration(String name) {
    return !isForbidden(name);
  }

  /// Получить список запрещённых слов (для отображения в UI).
  static List<String> get forbiddenWords => _forbidden.toList()..sort();
}