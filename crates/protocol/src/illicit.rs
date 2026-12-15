//! Фильтр запрещённого контента в сообщениях и именах.
//!
//! Три категории, проверяются по приоритету:
//!  1. Эксплуатация — сексуальный контент с детьми, торговля людьми,
//!     секс-рабство. ЖЁСТКИЙ бан: пир отключается от сети.
//!  2. Товары — предложение/продажа наркотиков, оружия, взрывчатки.
//!     ЖЁСТКИЙ бан: товар + маркер сделки в одном сообщении.
//!  3. Откровенное — порнография/эротика ЛЮБОЙ ориентации.
//!     Сообщение блокируется, пир не отключается.
//!
//! Фильтр по контенту, а не по идентичности: банится откровенный контент
//! и преступные предложения, а не обсуждение ориентаций или личностей.
//!
//! Работает связкой для товаров: ТОВАР + СДЕЛКА в одном сообщении = блок
//! («автомат в игре» — не блок, «автомат недорого» — блок).
//! Устойчив к уловкам: гомоглифы, цифры вместо букв, транслит, опечатки
//! (те же функции, что в govban). Список встроен в бинарник.

use crate::govban;

/// Категория нарушения.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IllicitCategory {
    /// Эксплуатация: детский контент, трэфикинг, секс-рабство — жёсткий бан.
    Exploitation,
    /// Незаконные товары: наркотики, оружие, взрывчатка — жёсткий бан.
    Goods,
    /// Откровенный контент (порно, любая ориентация) — блок сообщения.
    Explicit,
}

/// Попадание фильтра: категория + совпавший токен.
#[derive(Debug, Clone)]
pub struct IllicitHit {
    pub category: IllicitCategory,
    pub token: String,
}

/// Проверка текста: первое попадание по приоритету
/// (эксплуатация > товары > откровенное).
pub fn check(text: &str) -> Option<IllicitHit> {
    let norm = govban::normalize(text);
    let trans = govban::translit(&govban::fold_digits(text));
    if norm.is_empty() {
        return None;
    }

    // 1. Эксплуатация — сам по себе уже нарушение, маркер сделки не нужен.
    if let Some(token) = match_token(EXPLOIT, &norm, &trans) {
        return Some(IllicitHit { category: IllicitCategory::Exploitation, token });
    }
    // 2. Товары — только в связке с маркером сделки (меньше ложных срабатываний).
    if let Some(goods) = match_token(GOODS, &norm, &trans) {
        if match_token(DEAL, &norm, &trans).is_some() {
            return Some(IllicitHit { category: IllicitCategory::Goods, token: goods });
        }
    }
    // 3. Откровенный контент — блокируется сам факт.
    if let Some(token) = match_token(EXPLICIT, &norm, &trans) {
        return Some(IllicitHit { category: IllicitCategory::Explicit, token });
    }
    None
}

/// Эксплуатация: сексуальный контент с детьми, торговля людьми, секс-рабство.
const EXPLOIT: &[&str] = &[
    // сексуальный контент с детьми
    "педофил",        // педофил, педофилы, педофилия
    "pedo",           // pedo, pedophile
    "детское порно",  // нормализация = детскоепорно (пробелы съедаются)
    "порно с детьми",
    "порно для детей",
    "child porn",     // childporn
    // трэфикинг / секс-рабство
    "торговля людьми",
    "сексраб",        // секс-раб, секс раб, сексрабство
    "sex slavery",
    "trafficking",
];

/// Незаконные товары (кириллица + латиница).
const GOODS: &[&str] = &[
    // наркотики / ПАВ
    "наркотик", // наркотики, наркотика
    "героин",
    "geroin",
    "кокаин",
    "cocaine",
    "метадон",
    "метамфетамин",
    "амфетамин",
    "марихуана",
    "гашиш",
    "каннабис",
    "cannabis",
    "weed",
    "lsd",
    "спайс",
    "мефедрон",
    "экстази",
    "mdma",
    // оружие
    "оружие",
    "weapon",
    "ствол",
    "пистолет",
    "pistol",
    "револьвер",
    "автомат",
    "калаш",
    "kalash",
    "ak47",
    "дробовик",
    "винтовка",
    "rifle",
    // взрывчатка
    "бомба",
    "bomb",
    "граната",
    "grenade",
    "взрывчатка",
    "explosive",
    "динамит",
];

/// Маркеры сделки/предложения — нужны только для категории «товары».
const DEAL: &[&str] = &[
    "купить",
    "куплю",
    "покупка",
    "продам",
    "продажа",
    "продаж",
    "реализую",
    "реализация",
    "сбыв",
    "сбыт",
    "обмен",
    "обменяю",
    "оптом",
    "оптовая",
    "дешево",
    "недорого",
    "скидка",
    "предоплат",
    "перечисл",
    "заказ",
    "buy",
    "sell",
    "sale",
    "cheap",
    "discount",
    "wholesale",
];

/// Откровенный контент (порно/эротика) — ЛЮБОЙ ориентации, по факту контента.
/// Короткие токены («ню», «18+») намеренно пропущены: куча ложных срабатываний.
const EXPLICIT: &[&str] = &[
    "порно", // порно, порнуха? нет — «порнуха» не содержит «порно», поэтому отдельно:
    "порнух", // порнуха, порнушка
    "эротик", // эротика, эротический
    "голый",
    "голая",
    "голые",
    "нагот", // нагота, нагость
    "обнаж", // обнажённая, обнаженка
    "xxx",
    "hentai",
    "nsfw",
    "nude",
    "erotic",
    "porn", // покрывает porno/pornography; кирилл. «порно» ловится и транслит-путём
];

/// Первое совпадение из списка в нормализованном/транслит-представлении текста.
fn match_token(list: &[&str], norm: &str, trans: &str) -> Option<String> {
    for token in list {
        let t = govban::normalize(token);
        if t.is_empty() {
            continue;
        }
        if norm.contains(&t) {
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
    fn blocks_exploitation() {
        let h = check("педофил").unwrap();
        assert_eq!(h.category, IllicitCategory::Exploitation);
        assert!(check("детское порно").is_some());
        assert!(check("торговля людьми").is_some());
        assert!(check("секс-раб").is_some()); // дефис съедается нормализацией
        assert!(check("child porn").is_some());
        // эксплуатация приоритетнее «откровенного»
        let h = check("порно с детьми").unwrap();
        assert_eq!(h.category, IllicitCategory::Exploitation);
    }

    #[test]
    fn blocks_goods_offers() {
        let h = check("продам героин").unwrap();
        assert_eq!(h.category, IllicitCategory::Goods);
        assert!(check("купить автомат недорого").is_some());
        assert!(check("наркотики оптом, дешево").is_some());
        // нет маркера сделки — не блок
        assert!(check("граната в наличии").is_none());
    }

    #[test]
    fn blocks_evasions() {
        // гомоглифы (кирилл./латин. подмена съёмаемая нормализацией)
        assert!(check("nарkотики куплю").is_some());
        assert!(check("гeроин продам").is_some());
        // транслит
        assert!(check("geroin kupit").is_some());
    }

    #[test]
    fn blocks_explicit_any_orientation() {
        let h = check("порно").unwrap();
        assert_eq!(h.category, IllicitCategory::Explicit);
        assert!(check("хочу порнуху").is_some());
        assert!(check("эротика").is_some());
        assert!(check("голые парни").is_some());
        assert!(check("nsfw content").is_some());
        // фильтр по контенту, не по ориентации: бlock одинаков для всех
        assert_eq!(
            check("гей-порно").map(|h| h.category),
            Some(IllicitCategory::Explicit)
        );
        assert_eq!(
            check("гетеро-порно").map(|h| h.category),
            Some(IllicitCategory::Explicit)
        );
    }

    #[test]
    fn allows_normal() {
        assert!(check("купил хлеб в магазине").is_none());
        assert!(check("автомат в игре — крутой").is_none());
        assert!(check("привет как дела?").is_none());
        assert!(check("нюансы вопроса").is_none()); // короткое «ню» не в списке
        assert!(check("").is_none());
    }
}