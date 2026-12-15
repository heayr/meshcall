//! Фильтр нецензурной и оскорбительной лексики в именах и сообщениях.
//!
//! Банятся именно грубые слова и ругательства (ник «блядь», «хуй», «fuck»,
//! «shit» и т.п.) — не идентичности и не обсуждение каких-либо групп.
//! Это фильтр грубости: такие ники нельзя ставить себе, чужие с такими
//! никами отключаются при подключении; в сообщениях — блокируются/скрываются.
//!
//! Устойчив к завуалированию:
//!  - гомоглифы (кириллица вместо латиницы и наоборот);
//!  - цифры вместо букв (0→o, 1→l, 3→e, 4→a, 5→s, 7→t) + альтернативный
//!   leet-фолд (1→i, 2→z, 6→b, 9→g): «п1зда», «sh1t»;
//!  - символы и пробелы внутри слов: «х*й», «f*ck», «s**t»;
//!  - вырезанные гласные: «хй», «пздр», «btch», «fvck»;
//!  - нечёткое совпадение: расстояние Левенштейна ≤ 1 по целой строке
//!    без гласных («s**t» → «st» против корня «sht»);
//!  - иностранный мат (английский, немецкий) — отдельный список корней.

use crate::govban;

/// Корни мата и ругательства (кириллица).
/// Короткие омонимичные корни намеренно пропущены («еб» ≠ «небо»,
/// «сук» ≠ «сукно») — вместо них более длинные и безопасные варианты.
const TOKENS: &[&str] = &[
    // ── мат: корни ──
    "хуй",  // хуй, хуйло, нахуй, похуй, хуйня
    "хуе",  // хуесос, хуев, хуеплет
    "хуя",  // хуя, хуячить
    "пизд", // пизда, пиздец, пиздюк
    "бля",  // бля, блядь, бляха
    "еба",  // ебать, ебаный, поебать (не «еб» — иначе «небо»)
    "ебать",// е*ать через fuzzy «бть»
    "ебл",  // еблан
    "ебу",  // ебу, поебу
    "ебн",  // ебнутый, ъебнутый
    "ёб",   // ёб твою, ёбарь
    "заеб", // заебись, заебал, заебало
    // ── оскорбления / ругательные прозвища ──
    "сука", // сука, сукам (не «сук» — иначе «сукно», фамилия Сук)
    "суки", // множественное «суки»
    "мудак", // мудак, мудaki
    "мудил", // мудила
    "залуп", // залупа
    "гандон",
    "дебил",
    "пидор", // ругательное прозвище
    "пидар", // пидарас
    "дерьм", // дерьмо, дерьмовый
];

/// Иностранный мат (латиница): английский, немецкий, транслит.
const FOREIGN: &[&str] = &[
    // ── английский ──
    "fuck",   // fuck, fucking, motherfucker
    "phuck",  // phuck (завуалирование через ph)
    "shit",   // shit, bullshit, shitface
    "bitch",  // bitch, btch через гласные
    "cunt",
    "cock",
    "pussy",
    "prick",
    "twat",
    "whore",
    "slut",
    "dick",
    "asshole",
    "nigg",   // nigger, nigga
    "faggot",
    "bastard",
    // ── немецкий ──
    "fick",    // ficken
    "huren",   // hurensohn
    "scheisse",// scheiße (ß заменят на ss в check)
    // ── транслит русского ──
    "huy",
    "pizda",
    "pizdec",
    "blya",
    "ebalo",
    "suka",
    "mudak",
    "pidor",
    "pidaras",
    "zhopa",
    "gandon",
    "zalupa",
];

/// Альтернативныйleet-фолд цифр: 1→i, 2→z, 6→b, 9→g (+ общие с govban).
fn fold_digits_alt(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'i',
            '2' => 'z',
            '3' => 'e',
            '4' => 'a',
            '5' => 's',
            '6' => 'b',
            '7' => 't',
            '9' => 'g',
            other => other,
        })
        .collect()
}

/// Нижний регистр, только буквы (цифры и символы отбрасываются).
fn letters(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect()
}

fn is_vowel(c: char) -> bool {
    matches!(
        c,
        'а' | 'е' | 'ё' | 'и' | 'о' | 'у' | 'ы' | 'э' | 'ю' | 'я' | 'a' | 'e' | 'i' | 'o' | 'u'
    )
}

/// Вырезание гласных: ловит «х*й»→«хй», «f*ck»→«fck», «s**t»→«st».
fn strip_vowels(s: &str) -> String {
    s.chars().filter(|c| !is_vowel(*c)).collect()
}

/// Двухбуквенные «скелеты», безопасные для ТОЧНОГО совпадения всей строки.
/// «хй» как целая строка не встречается в нормальных словах; «ск»/«бл» —
/// запрещены (ловили бы «сказка», «блок», «блонди»). Поэтому для двухбуквенных
/// скелетов ищем точное совпадение, а не подстроку («сухой» → «схй» ≠ «хй»).
const STRIPPED_SAFE_2: &[&str] = &["хй"];

/// Нечёткое совпадение по целой строке без гласных (расстояние Левенштейна ≤ 1):
/// «s**t» → «st» против скелета корня «sht» — ловится опечатка/завуалирование.
fn fuzzy_stripped(stripped: &str, sk: &str) -> bool {
    let a: Vec<char> = stripped.chars().collect();
    govban::levenshtein_le(&a, sk, 1)
}

/// Возвращает Some(корень), если строка содержит мат/оскорбление — в том
/// числе завуалированный (символы, цифры, вырезанные гласные, гомоглифы,
/// транслит, опечатки). Проверяются четыре пути:
///  1. нормализация (гомоглифы+цифры) — подстрока;
///  2. транслит кириллицы (для корней ≥4 символов) — подстрока;
///  3. скелет без гласных — подстрока (≥3) или точное совпадение («хй»);
///  4. нечёткое совпадение скелета по целой строке (≤1).
pub fn check(s: &str) -> Option<String> {
    // ß → ss (иначе «scheiße» не совпадёт с корнем «scheisse»)
    let s = s.trim().replace('ß', "ss").replace('ẞ', "ss");
    if s.is_empty() {
        return None;
    }
    let norm = govban::normalize(&s); // гомоглифы + цифры → латиница
    let alt = govban::normalize(&fold_digits_alt(&s)); // альтернативный leet-фолд
    let trans = govban::translit(&govban::fold_digits(&s)); // транслит
    let trans_alt = govban::translit(&fold_digits_alt(&s)); // транслит с alt-фолдом
    let stripped = strip_vowels(&letters(&s)); // скелет без гласных

    for token in TOKENS.iter().chain(FOREIGN.iter()) {
        // 1. прямое вхождение после нормализации (и после alt-фолда цифр)
        let t_norm = govban::normalize(token);
        if !t_norm.is_empty() && (norm.contains(&t_norm) || alt.contains(&t_norm)) {
            return Some((*token).to_string());
        }
        // 2. транслит-путь (корни ≥4 символов; alt-фолд ловит «6ля» → «blya»)
        let tt = govban::translit(&govban::fold_digits(token));
        if token.chars().count() >= 4 && !tt.is_empty()
            && (trans.contains(&tt) || trans_alt.contains(&tt))
        {
            return Some((*token).to_string());
        }
        // 3. скелет без гласных: подстрока для длинных, точное совпадение для «хй»
        let sk = strip_vowels(token);
        let skn = sk.chars().count();
        if skn >= 3 && stripped.contains(&sk) {
            return Some((*token).to_string());
        }
        if skn == 2 && STRIPPED_SAFE_2.contains(&sk.as_str()) && stripped == sk {
            return Some((*token).to_string());
        }
        // 4. нечёткое совпадение по целой строке без гласных («s**t» → «st»)
        if skn >= 3 && fuzzy_stripped(&stripped, &sk) {
            return Some((*token).to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_plain_ru_profanity() {
        for bad in [
            "хуй", "хуйло", "нахуй", "похуй", "хуйня", "хуесос", "пизда", "пиздец",
            "бля", "блядь", "ебать", "ебаный", "еблан", "заебись", "ёб", "сука",
            "суки", "мудак", "мудила", "залупа", "гандон", "дебил", "пидорас",
            "дерьмо",
        ] {
            assert!(check(bad).is_some(), "не забанено: {bad}");
        }
    }

    #[test]
    fn blocks_foreign_profanity() {
        for bad in [
            "fuck", "fucking", "motherfucker", "phuck", "shit", "bullshit", "bitch",
            "cunt", "cock", "pussy", "prick", "twat", "whore", "slut", "dick",
            "asshole", "nigger", "faggot", "bastard", "ficken", "hurensohn",
            "scheiße", "go fuck yourself",
        ] {
            assert!(check(bad).is_some(), "не забанено: {bad}");
        }
    }

    #[test]
    fn blocks_veiled_profanity() {
        for bad in [
            "х*й", "х-у-й", "х у й", "ху1й", "п1зда", "п*з*д*а", "пздр", "бля@ть",
            "6ля", "f*ck", "fck", "fvck", "s**t", "st", "sh1t", "btch", "су*ка",
            "е*ать", "м*дак",
        ] {
            assert!(check(bad).is_some(), "завуалированное не забанено: {bad}");
        }
    }

    #[test]
    fn blocks_translit_profanity() {
        for bad in ["pizda", "pizdec", "ebalo", "zhopa", "gandon", "zalupa", "pidoras"] {
            assert!(check(bad).is_some(), "транслит не забанен: {bad}");
        }
    }

    #[test]
    fn allows_normal_names() {
        for ok in [
            "Кока-Кола", "хулиган", "небо", "сукно", "Сказка", "Блонди", "Potato",
            "Иван", "alex.petrov", "meshcall user", "котёнок", "Привет мир",
            "сухой", "Шторм", "Скакалка", "", "12345",
        ] {
            assert!(check(ok).is_none(), "ложное срабатывание: {ok}");
        }
    }
}