//! Мелкие утилиты: короткий peer-id, hex-кодирование, видеопоток.

use crate::*;

pub(crate) fn short_id(id: PeerId) -> String {
    id.to_hex()[..8].to_string()
}

/// Кадр видео: JPEG → `Handle::from_rgba` (сырые пиксели).
///
/// Почему не `Handle::from_bytes`: iced_wgpu кэширует изображения только по
/// `handle.id()`, а `from_bytes` выдаёт уникальный id на каждый кадр — промах
/// кэша = `upload_raster` возвращает `None`, кадр пропускается, пока воркер
/// асинхронно декодирует JPEG → мерцание видео. `from_rgba` рендерер грузит
/// синхронно (iced_wgpu/src/image/cache.rs — «Load RGBA handles synchronously»),
/// кадр рисуется в том же UI-кадре. При ошибке декода — `None`: вызывающий
/// сторона оставляет предыдущий кадр, а не затирает его пустым.
pub(crate) fn video_handle(jpeg: &[u8]) -> Option<iced::widget::image::Handle> {
    let rgba = image::load_from_memory(jpeg).ok()?.to_rgba8();
    Some(iced::widget::image::Handle::from_rgba(
        rgba.width(),
        rgba.height(),
        rgba.into_raw(),
    ))
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}
