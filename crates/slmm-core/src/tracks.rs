//! Список треков: из имени файла получить название с исполнителем, разложить
//! папку по порядку и перейти к соседнему треку. Только строки и индексы:
//! файловой системы и терминала здесь нет.
//!
//! Порт `src/core/tracks.h`.

use std::cmp::Ordering;

/// Часть пути после последнего разделителя. Оба вида: путь приходит и из
/// Win32, и из настроек.
fn base_name(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(separator) => &path[separator + 1..],
        None => path,
    }
}

/// Имя без расширения. Точка в начале — часть имени (`.hidden`), а не расширение.
fn without_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(0) | None => name,
        Some(dot) => &name[..dot],
    }
}

fn trim_spaces(text: &str) -> &str {
    text.trim_matches(|symbol| symbol == ' ' || symbol == '\t')
}

/// Подходит ли файл как трек. Список узкий: то, что играет `slmm-audio`.
pub fn has_audio_extension(path: &str) -> bool {
    let name = base_name(path);
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    if dot == 0 {
        return false;
    }
    let extension = name[dot..].to_ascii_lowercase();
    matches!(extension.as_str(), ".mp3" | ".wav" | ".m4a" | ".aac")
}

/// Название и исполнитель из имени файла.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackInfo {
    /// Имя без расширения и без последней пары скобок.
    pub title: String,
    /// То, что стоит в последних скобках; пусто, если скобок нет.
    pub artist: String,
}

/// «first light (demo artist).mp3» даёт название «first light» и исполнителя
/// «demo artist». Скобки берутся последние: впереди часто стоят служебные
/// пометки — «(2020 Remaster)», «(Official Audio)», «(flac)».
pub fn track_info_from_path(path: &str) -> TrackInfo {
    let name = without_extension(base_name(path));

    let Some(close) = name.rfind(')') else {
        return TrackInfo {
            title: trim_spaces(name).to_owned(),
            artist: String::new(),
        };
    };
    let Some(open) = name[..close].rfind('(') else {
        return TrackInfo {
            title: trim_spaces(name).to_owned(),
            artist: String::new(),
        };
    };
    if open + 1 >= close {
        // Пустая пара скобок исполнителем не считается.
        return TrackInfo {
            title: trim_spaces(name).to_owned(),
            artist: String::new(),
        };
    }
    TrackInfo {
        title: trim_spaces(&name[..open]).to_owned(),
        artist: trim_spaces(&name[open + 1..close]).to_owned(),
    }
}

/// Часть имени файла, безопасная для Windows: недопустимые символы и
/// управляющие байты заменяются подчёркиванием, крайние точки и пробелы
/// снимаются. UTF-8 не трогается, поэтому кириллица остаётся читаемой;
/// обрезка по лимиту не разрывает многобайтовый символ.
pub fn safe_file_part(text: &str, limit: usize) -> String {
    let mut out = String::with_capacity(text.len().min(limit));
    for symbol in text.chars() {
        let forbidden = (symbol.is_ascii() && (symbol as u32) < 0x20)
            || matches!(symbol, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*');
        out.push(if forbidden { '_' } else { symbol });
    }

    if out.len() > limit {
        let mut end = limit;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    // Обрезка могла оставить точку или пробел на краю — снимаем и их.
    out.trim_matches(|symbol| symbol == ' ' || symbol == '.')
        .to_owned()
}

/// длинного пути поставили бы «B.mp3» перед «A.mp3». Регистр ASCII не
/// учитывается. Сортировка устойчивая.
pub fn sort_tracks_by_file_name(tracks: &mut [String]) {
    tracks.sort_by(|left, right| compare_file_names(base_name(left), base_name(right)));
}

fn compare_file_names(left: &str, right: &str) -> Ordering {
    let mut left = left.bytes().map(|byte| byte.to_ascii_lowercase());
    let mut right = right.bytes().map(|byte| byte.to_ascii_lowercase());
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => match a.cmp(&b) {
                Ordering::Equal => {}
                other => return other,
            },
        }
    }
}

/// Переход по кругу: назад от первого трека даёт последний. Вызов без
/// выбранного трека (`index < 0`) начинает с края, в котором идёт движение.
pub fn advance_index(index: i32, count: i32, delta: i32) -> i32 {
    if count <= 0 {
        return -1;
    }
    if index < 0 || index >= count {
        return if delta >= 0 { 0 } else { count - 1 };
    }
    let step = delta % count;
    (index + step + count) % count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_title_and_artist() {
        let simple = track_info_from_path("first light (demo artist).mp3");
        assert_eq!(simple.title, "first light");
        assert_eq!(simple.artist, "demo artist");

        // Исполнитель — последняя пара скобок: пометки о ремастере стоят впереди.
        let mastered = track_info_from_path("C:\\Music\\song (2020 Remaster) (live).wav");
        assert_eq!(mastered.title, "song (2020 Remaster)");
        assert_eq!(mastered.artist, "live");

        let plain = track_info_from_path("/music/just a title.mp3");
        assert_eq!(plain.title, "just a title");
        assert_eq!(plain.artist, "");

        // Пустые скобки исполнителем не считаются, пробелы вокруг них съедаются.
        let empty = track_info_from_path("title ().mp3");
        assert_eq!(empty.title, "title ()");
        assert_eq!(empty.artist, "");
        let spaced = track_info_from_path("  song   (  artist  ).mp3");
        assert_eq!(spaced.title, "song");
        assert_eq!(spaced.artist, "artist");

        // Имя без расширения — тоже трек.
        let no_extension = track_info_from_path("song (artist)");
        assert_eq!(no_extension.title, "song");
        assert_eq!(no_extension.artist, "artist");

        // Скрытый файл: ведущая точка — часть имени.
        let hidden = track_info_from_path(".hidden (artist).mp3");
        assert_eq!(hidden.title, ".hidden");
        assert_eq!(hidden.artist, "artist");
    }

    #[test]
    fn audio_extension_accepts_only_mp3_and_wav() {
        assert!(has_audio_extension("song.mp3"));
        assert!(has_audio_extension("song.MP3"));
        assert!(has_audio_extension("C:\\Music\\song.wav"));
        assert!(!has_audio_extension("song.mp4"));
        assert!(has_audio_extension("song.m4a"));
        assert!(has_audio_extension("song.AAC"));
        assert!(!has_audio_extension("song.ts"));
        assert!(!has_audio_extension("song"));
        // Точки в имени папки расширением файла не считаются.
        assert!(!has_audio_extension("C:\\old.2020\\notes.txt"));
        assert!(has_audio_extension("C:\\old.2020\\song.mp3"));
        assert!(!has_audio_extension(".mp3"));
    }

    #[test]
    fn safe_parts_drop_forbidden_characters_and_edges() {
        assert_eq!(safe_file_part("a<b>:c?.mp3", 96), "a_b__c_.mp3");
        assert_eq!(safe_file_part("  .hidden.  ", 96), "hidden");
        assert_eq!(safe_file_part("", 96), "");
        // Управляющий байт тоже заменяется.
        assert_eq!(safe_file_part("a\tb", 96), "a_b");
        // Кириллица не портится.
        assert_eq!(safe_file_part("Название песни", 96), "Название песни");
    }

    #[test]
    fn safe_parts_truncate_without_breaking_utf8() {
        // «аб» — по два байта на букву.
        assert_eq!(safe_file_part("абв", 4), "аб");
        assert_eq!(safe_file_part("абв", 3), "а");
        let cut = safe_file_part("абв", 5);
        assert_eq!(cut, "аб");
        assert!(cut.is_char_boundary(cut.len()));
    }

    #[test]
    fn sorts_by_file_name_not_by_path() {
        let mut tracks: Vec<String> = vec![
            "/music/z/last.mp3".to_owned(),
            "/music/a/first.mp3".to_owned(),
            "/music/M/middle.MP3".to_owned(),
        ];
        sort_tracks_by_file_name(&mut tracks);
        assert_eq!(tracks[0], "/music/a/first.mp3");
        assert_eq!(tracks[1], "/music/z/last.mp3");
        assert_eq!(tracks[2], "/music/M/middle.MP3");
    }

    #[test]
    fn index_moves_in_a_circle() {
        assert_eq!(advance_index(0, 3, 1), 1);
        assert_eq!(advance_index(2, 3, 1), 0);
        assert_eq!(advance_index(0, 3, -1), 2);
        assert_eq!(advance_index(-1, 3, 1), 0); // ничего не выбрано — первый
        assert_eq!(advance_index(-1, 3, -1), 2); // назад — последний
        assert_eq!(advance_index(0, 1, 1), 0); // один трек стоит на месте
        assert_eq!(advance_index(0, 0, 1), -1); // пустого списка нет
        assert_eq!(advance_index(7, 3, 1), 0); // индекс вне списка — как «не выбрано»
    }
}
