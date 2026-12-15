//! Детект ссылок в сообщениях.
//!
//! Отправка ссылок запрещена без явного разрешения юзера (тумблер в
//! настройках, по умолчанию выключен). Детектор простой и намеренно
//! консервативный: http/https/www/ftp и «домен.tld» вида word.ru (tld ≥ 2
//! латинских букв). Версии «1.2», «dec.» и кириллические подстроки
//! ссылкой не ловятся.

/// True, если строка похожа на ссылку или домен.
pub fn contains_link(s: &str) -> bool {
    let lower = s.to_lowercase();
    if lower.contains("http")
        || lower.contains("www.")
        || lower.contains("ftp://")
    {
        return true;
    }
    // домен вида word.tld: слово из латиницы/цифр/дефисов с точкой внутри,
    // где последняя часть — ≥2 латинских букв
    for word in lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')) {
        let parts: Vec<&str> = word.split('.').collect();
        if parts.len() < 2 {
            continue;
        }
        let tld = parts[parts.len() - 1];
        let has_domain_part = parts[..parts.len() - 1].iter().any(|p| !p.is_empty());
        if tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) && has_domain_part {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_links() {
        for bad in [
            "https://example.com",
            "http://meshcall.local/x",
            "www.youtube.com/watch?v=1",
            "ftp://files.org/pub",
            "github.com/heayr/meshcall",
            "site.ru",
            "link: example.com",
        ] {
            assert!(contains_link(bad), "не обнаружено: {bad}");
        }
    }

    #[test]
    fn allows_plain_text() {
        for ok in [
            "привет, как дела?",
            "версия 1.2",
            "Dec. 15",
            "кока-кола",
            "a.b",
            "12345",
            "",
        ] {
            assert!(!contains_link(ok), "ложное срабатывание: {ok}");
        }
    }
}