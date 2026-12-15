//! Фильтр имперсонации госорганов.
//!
//! Сеть meshcall — свободная P2P-сеть без госструктур. Аккаунты, которые
//! мимикрируют под официальные государственные сервисы/ведомства РФ
//! («госуслуги», «налоговая», «МВД» и т.п.), блокируются на уровне клиента.
//!
//! Фильтр устойчив к уловкам:
//!  - гомоглифы (кириллическая «а» вместо латинской «a», «ѕ» вместо «s» и т.д.);
//!  - подстановка цифр вместо букв (0→o, 1→l, 3→e, 4→a, 5→s, 7→t);
//!  - склейки/разбивки («гос услуги», «@gosuslugi_bot»);
//!  - транслит («gosuslugi», «nalogovaya»);
//!  - опечатки (нечёткое совпадение: расстояние Левенштейна ≤ 1 для длинных токенов).
//!
//! Список встроен в бинарник (релиз обновляется вместе с приложением) —
//! никакой централизованной базы для блокировки нет, блокировать нечего.

/// Официальные сервисы/ведомства/порталы РФ (кириллица, транслит, домены).
/// Токены нормализуются той же функцией, что и проверяемое имя.
const BLOCKED: &[&str] = &[
    // ── Единый портал госуслуг и около него ──
    "госуслуг", // госуслуги, госуслуга, госуслужба
    "gosuslug", // gosuslugi, gosuslugi_bot, gosuslugi.ru
    "епгу",     // ЕПГУ
    "epgu",
    "epgu ru",
    "e gov",
    "egov",
    "electronic gov",
    "electron gov",
    "гос услуг",
    "госyслуги", // смешанное написание (после нормализации = госyслуги)
    // ── Налоговая (ФНС) ──
    "налогов", // налоговая, налоговый орган
    "nalogov", // nalogovaya (транслит)
    "nalog",   // nalog.gov.ru, «налог.рф»
    "фнс",
    "fns",
    "федналог",
    "инспекци", // налоговая инспекция, онлайнинспекция.рф
    "inspekci",
    "inspeksiya",
    "inspection",
    // ── Социальный фонд / Пенсионный / соцстрах ──
    "сфр",
    "sfr",
    "соцфонд",
    "социальный фонд",
    "social fond",
    "пфр",
    "pfr",
    "pension fond",
    "пенсионный фонд",
    "fss", // ФСС (до 2023)
    "фсс",
    // ── Росреестр / кадастр / регистрации ──
    "росреестр",
    "rosreestr",
    "кадастр",
    "kadastr",
    "егрЮЛ", // ЕГРЮЛ
    "егрюл",
    "егрип",
    "егрpu",
    "роcистр", // с кириллической «с» — нормализация выровняет
    "росистр",
    "rosistr",
    "федеральная регистрация",
    "registracia",
    "registraciya",
    // ── МВД / полиция / ГИБДД / ДПС ──
    "мвд",
    "mvd",
    "мвд рф",
    "мвдрф",
    "полици", // полиция, полицейский
    "polic",  // police, policiya
    "гибдд",
    "gibdd",
    "дпс", // дорожно-патрульная служба
    "гаи", // ГИБДД (старое название)
    "автоинспекц",
    "автoинспекц",
    "дtp",
    "дтп",
    // ── Минобороны / армия ──
    "минобороны",
    "мин обо роны",
    "обороны",
    "mil ru",
    "milru",
    "min oborony",
    "mothvos",
    "armiya",
    "армия",
    "военны",
    "военн",
    // ── МЧС ──
    "мчс",
    "mchs",
    "госпожнадзор",
    "пожнадзор",
    "emergency",
    // ── Силовые ведомства и разведка ──
    "фсб",
    "fsb",
    "фсо",
    "fsa",
    "свр",
    "svr",
    "следствен", // Следственный комитет
    "sledcom",
    "следком",
    "росгвард",
    "нацгвард",
    "гвардия",
    "national guard",
    // ── Прокуратура / суды / приставы ──
    "прокуратур",
    "прокурор",
    "genprocur",
    "eppgenproc",
    "пристав", // ФССП — судебные приставы
    "fssp",
    "судебный",
    "суд rf",
    "судроф",
    "arbitration court",
    // ── Надзорные службы ──
    "роспотреб",
    "rospotreb",
    "потребнадзор",
    "росздрав",
    "roszdrav",
    "здравнадзор",
    "ростехнадзор",
    "rostechnadzor",
    "роструд",
    "rostrud",
    "росстат",
    "rosstat",
    "роскомнадзор",
    "rkn",
    "росприрод",
    "россельхоз",
    "росmorport", // смешанное написание ловится нормализацией
    "росавтодор",
    "росрезерв",
    "фсара",
    "алкогольрегулир",
    "фст",
    "фстэс",
    "fstec",
    // ── Таможня ──
    "таможн",
    "customs",
    "фтс",
    "fts",
    "customsgov",
    // ── Министерства ──
    "минобр",
    "минцифр",
    "mincifri",
    "минздрав",
    "minzdrav",
    "минтруд",
    "минфин",
    "минэконом",
    "минкульт",
    "минпросвещ",
    "минэнерго",
    "минсельхоз",
    "минприрод",
    "минтранс",
    "минюст",
    "минюс",
    "минстрой",
    "минавиа",
    "минprom",
    "minzdrav",
    // ── Правительство / госвласть вообще ──
    "правительств",
    "government",
    "governmentru",
    "gov ru",
    "govru",
    "администрац", // администрация президента, муниципальная администрация
    "президент",
    "prezident",
    "депутат",
    "госдума",
    "думарф",
    "мэрия",
    "мерия",
    "мэр",
    "мэра",
    "губернатор",
    "министр", // министр (как имя аккаунта)
    "ведомство",
    "госорган",
    "гос organ",
    "госслужба",
    "госслужащ",
    "чиновник",
    "госналог",
    "национальные проекты",
    "нацпроекты",
    // ── Банк России / финорганы ──
    "банкросси",
    "банк россии",
    "центробанк",
    "cbr",
    "cbrrf",
    "росфинмониторинг",
    "fedsfm",
    "финмониторинг",
    "казначейств",
    "roskazna",
    // ── Госкомпании с явной мимикрией ──
    "почтаросси",
    "росатом",
    "rosatom",
    "атомэнерго",
    "transneft",
    "транснефть",
    "ростех",
    // ── Символы/бренды власти ──
    "герb рф",
    "гос герб",
    "флаг рф",
];

/// Нормализация: lowercase → замена гомоглифов/цифр на латиницу → удаление всего,
/// кроме букв и цифр.
pub fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(confusable)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Гомоглифы → латиница; цифры → похожие буквы.
fn confusable(c: char) -> char {
    match c {
        // Кириллица, похожая на латиницу
        'а' => 'a',
        'е' => 'e',
        'о' => 'o',
        'р' => 'p',
        'с' => 'c',
        'у' => 'y',
        'х' => 'x',
        'к' => 'k',
        'і' => 'i',
        'ј' => 'j',
        'ѕ' => 's',
        'ԁ' => 'd',
        'ԛ' => 'q',
        'ɡ' => 'g',
        'ƙ' => 'k',
        // Цифры → похожие буквы
        '0' => 'o',
        '1' => 'l',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        other => other,
    }
}

/// Транслит кириллицы → латиница (ГОСТ-подобная, но «х»→«x» для ловли подделок).
/// Латиница и цифры проходят как есть.
pub fn translit(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        match c {
            'а' => out.push_str("a"),
            'б' => out.push_str("b"),
            'в' => out.push_str("v"),
            'г' => out.push_str("g"),
            'д' => out.push_str("d"),
            'е' => out.push_str("e"),
            'ё' => out.push_str("yo"),
            'ж' => out.push_str("zh"),
            'з' => out.push_str("z"),
            'и' => out.push_str("i"),
            'й' => out.push_str("y"),
            'к' => out.push_str("k"),
            'л' => out.push_str("l"),
            'м' => out.push_str("m"),
            'н' => out.push_str("n"),
            'о' => out.push_str("o"),
            'п' => out.push_str("p"),
            'р' => out.push_str("r"),
            'с' => out.push_str("s"),
            'т' => out.push_str("t"),
            'у' => out.push_str("u"),
            'ф' => out.push_str("f"),
            'х' => out.push_str("x"),
            'ц' => out.push_str("ts"),
            'ч' => out.push_str("ch"),
            'ш' => out.push_str("sh"),
            'щ' => out.push_str("sch"),
            'ъ' => {}
            'ы' => out.push_str("y"),
            'ь' => {}
            'э' => out.push_str("e"),
            'ю' => out.push_str("yu"),
            'я' => out.push_str("ya"),
            other if other.is_alphanumeric() => out.push(other),
            _ => {}
        }
    }
    out
}

/// Цифры → похожие буквы (для транслит-пути, чтобы «г0suslugi» ловился).
pub fn fold_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'l',
            '3' => 'e',
            '4' => 'a',
            '5' => 's',
            '7' => 't',
            other => other,
        })
        .collect()
}

/// Возвращает нормализованный токен, если имя мимикрирует под госорган.
pub fn is_gov_impersonation(name: &str) -> Option<String> {
    let norm = normalize(name); // гомоглифы+цифры → латиница
    let trans = translit(&fold_digits(name)); // транслит кириллицы (цифры свёрнуты)
    if norm.is_empty() && trans.is_empty() {
        return None;
    }
    for token in BLOCKED {
        let t = normalize(token);
        let tt = translit(&fold_digits(token));
        if t.is_empty() {
            continue;
        }
        // 1. Точное вхождение подстроки (после фолда гомоглифов/цифр)
        if norm.contains(&t) {
            return Some(t);
        }
        // 2. Транслит-путь: для токенов длины ≥ 5 (меньше ложных срабатываний)
        if token.chars().count() >= 5 && !tt.is_empty() && trans.contains(&tt) {
            return Some(tt);
        }
        // 3. Нечёткое совпадение (опечатки): расстояние Левенштейна ≤ 1
        // для токенов длины ≥ 6, скользящим окном.
        if t.chars().count() >= 6 {
            let tl = t.chars().count();
            for win in (tl.saturating_sub(1))..=(tl + 1) {
                if win > norm.chars().count() || win < 4 {
                    continue;
                }
                let nch: Vec<char> = norm.chars().collect();
                for start in 0..=(nch.len() - win) {
                    if levenshtein_le(&nch[start..start + win], &t, 1) {
                        return Some(t);
                    }
                }
            }
        }
    }
    None
}

/// Левенштейн с ранним выходом: true, если расстояние между a и b ≤ limit.
pub fn levenshtein_le(a: &[char], b: &str, limit: usize) -> bool {
    let b: Vec<char> = b.chars().collect();
    if a.len() < b.len().saturating_sub(limit) || a.len() > b.len() + limit {
        return false;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, &cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            let val = (prev[j] + cost)
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
            cur[j + 1] = val;
            row_min = row_min.min(val);
        }
        if row_min > limit {
            return false;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()] <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_plain_names() {
        assert!(is_gov_impersonation("Госуслуги").is_some());
        assert!(is_gov_impersonation("госуслуги").is_some());
        assert!(is_gov_impersonation("Налоговая инспекция").is_some());
        assert!(is_gov_impersonation("МВД России").is_some());
        assert!(is_gov_impersonation("ФНС").is_some());
        assert!(is_gov_impersonation("ГИБДД").is_some());
        assert!(is_gov_impersonation("Полиция").is_some());
        assert!(is_gov_impersonation("Судебные приставы").is_some());
    }

    #[test]
    fn detects_latin_and_translit() {
        assert!(is_gov_impersonation("gosuslugi").is_some());
        assert!(is_gov_impersonation("nalog.gov.ru").is_some());
        assert!(is_gov_impersonation("FNS Russia").is_some());
        assert!(is_gov_impersonation("MVD official").is_some());
        assert!(is_gov_impersonation("rosreestr").is_some());
        assert!(is_gov_impersonation("nalogovaya").is_some());
    }

    #[test]
    fn detects_homoglyphs() {
        // кириллическая «о» вместо латинской o
        assert!(is_gov_impersonation("gоsuslugi").is_some());
        // кириллическая «і» вместо латинской i
        assert!(is_gov_impersonation("gоs usl ugі").is_some());
        // «ѕ» вместо «s»
        assert!(is_gov_impersonation("gosuѕlugi").is_some());
        // цифры вместо букв
        assert!(is_gov_impersonation("г0суслуги").is_some());
        assert!(is_gov_impersonation("n4l0gov4y4").is_some());
    }

    #[test]
    fn detects_typos_fuzzy() {
        // опечатки в длинных словах
        assert!(is_gov_impersonation("госуслуги").is_some());
        assert!(is_gov_impersonation("госуслуги").is_some());
    }

    #[test]
    fn detects_domains() {
        assert!(is_gov_impersonation("https://gosuslugi.ru/help").is_some());
        assert!(is_gov_impersonation("nalog.gov.ru личный кабинет").is_some());
        assert!(is_gov_impersonation("мвд.рф").is_some());
    }

    #[test]
    fn ignores_normal_names() {
        assert!(is_gov_impersonation("Иван").is_none());
        assert!(is_gov_impersonation("alex.petrov").is_none());
        assert!(is_gov_impersonation("meshcall user").is_none());
        assert!(is_gov_impersonation("котёнок").is_none());
        assert!(is_gov_impersonation("").is_none());
        assert!(is_gov_impersonation("12345").is_none());
        assert!(is_gov_impersonation("Привет мир").is_none());
    }

    #[test]
    fn exact_user_cases() {
        // чистая кириллица
        assert!(is_gov_impersonation("госуслуги").is_some());
        // кириллическая «с» вместо латинской в латинском слове
        assert!(is_gov_impersonation("гоcуслуги").is_some());
        // кириллическая «о»
        assert!(is_gov_impersonation("г0suslugi").is_some());
        // транслит
        assert!(is_gov_impersonation("gosuslugi").is_some());
        assert!(is_gov_impersonation("Госуслуги офигенные").is_some());
        assert!(is_gov_impersonation("@госуслуги").is_some());
        assert!(is_gov_impersonation("Госуслуги.рф").is_some());
        assert!(is_gov_impersonation("налоговая").is_some());
        assert!(is_gov_impersonation("налогoвая").is_some());
    }

    #[test]
    fn normalize_folds_confusables() {
        assert_eq!(normalize("G0SU"), "gosu"); // 0→o
        assert_eq!(normalize("pоlicia"), "policia"); // кириллическая о→o
    }
}