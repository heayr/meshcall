//! Фильтр нецензурной и оскорбительной лексики в именах.
//!
//! Банятся именно грубые слова и ругательства (ник «блядь», «хуй», «пидорас»
//! и т.п.) — не идентичности и не обсуждение каких-либо групп. Это фильтр
//! грубости: такие ники нельзя ставить себе, чужие с такими никами
//! отключаются при подключении.
//!
//! Работает на корнях (склонения покрыты): «бля» ловит блядь/бляха,
//! «пизд» — пиздец/пиздюк. Устойчив к уловкам тем же движком, что govban
//! и illicit: гомоглифы, цифры вместо букв, транслит, склейки/пробелы.

use crate::govban;

/// Корни мата и ругательства (кириллица) + латиница.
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
    "ебл",  // еблан
    "ебу",  // ебу, поебу
    "ёб",   // ёб твою, ёбарь
    // ── оскорбления / ругательные прозвища ──
    "сука",  // сука, сукам (не «сук» — иначе «сукно», фамилия Сук)
    "мудак", // мудак, мудaki
    "мудил", // мудила
    "залуп", // залупа
    "гандон",
    "дебил",
    "пидор", // ругательное прозвище
    "пидар", // пидарас
    // ── латиница (помимо транслит-пути) ──
    "huy",
    "pizda",
    "pizdec",
    "blyad",
    "ebalo",
    "suka",
    "mudak",
    "pidor",
    "pidaras",
    "zhopa",
    "gandon",
    "zalupa",
];

/// Попадание: нормализованный токен (кириллица) или транслит (латиница).
pub fn check(name: &str) -> Option<String> {
    let norm = govban::normalize(name);
    let trans = govban::translit(&govban::fold_digits(name));
    if norm.is_empty() && trans.is_empty() {
        return None;
    }
    for token in TOKENS {
        let t = govban::normalize(token);
        if !t.is_empty() && norm.contains(&t) {
            return Some(t);
        }
        // транслит-путь для длинных токенов (меньше ложных срабатываний)
        if token.chars().count() >= 5 {
            let tt = govban::translit(&govban::fold_digits(token));
            if !tt.is_empty() && trans.contains(&tt) {
                return Some(tt);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_basic_profanity() {
        assert!(check("хуй").is_some());
        assert!(check("нахуй").is_some());
        assert!(check("блядь").is_some());
        assert!(check("БЛЯДЬ").is_some());
        assert!(check("пидорас").is_some());
        assert!(check("ебать").is_some());
        assert!(check("пиздец").is_some());
        assert!(check("сука").is_some());
        assert!(check("мудак").is_some());
        assert!(check("залупа").is_some());
        assert!(check("гандон").is_some());
        // символы и пробелы съедаются нормализацией
        assert!(check("@блядь").is_some());
        assert!(check("б л я д ь").is_some());
    }

    #[test]
    fn blocks_latin_and_translit() {
        assert!(check("huy").is_some());
        assert!(check("pizda").is_some());
        assert!(check("blyad").is_some());
        assert!(check("pidoras").is_some());
        assert!(check("suka").is_some());
        assert!(check("mudak").is_some());
        // «сука» нормализуется в «cyka» (с→c, у→y, а→a)
        assert!(check("cyka").is_some());
    }

    #[test]
    fn allows_normal_names() {
        assert!(check("Иван").is_none());
        assert!(check("котёнок").is_none());
        assert!(check("хулиган").is_none()); // «ху» — не корень
        assert!(check("небо").is_none());    // «еб» — не корень
        assert!(check("сукно").is_none());   // «сук» — не корень
        assert!(check("сухарик").is_none());
        assert!(check("Potato").is_none());
        assert!(check("").is_none());
    }
}