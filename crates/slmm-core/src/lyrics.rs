//! Синхронный текст в формате LRC: метки `[mm:ss]`, доли секунды, повторные
//! метки, общий сдвиг `[offset:N]` и стабильная сортировка строк. Плюс
//! пользовательский сдвиг, окно видимых строк, запись LRC и правка меток.
//!
//! Переписано с `src/core/lyrics.h`. Время остаётся в миллисекундах `i64`:
//! `i32` переполняется на длинных записях (см. `reRust.md` §6.2).

use crate::text::{digit_value, is_digit};

/// Одна строка текста: время в миллисекундах и сам текст. Порядок строк
/// всегда отсортирован по времени — на это опирается окно видимых строк.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricLine {
    pub time: i64,
    pub text: String,
}

/// Разобранный LRC. `offset` уже применён к меткам, `has_offset` говорит, был
/// ли тег в файле: при записи он не дублируется.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub offset: i64,
    pub has_offset: bool,
}

/// `[mm:ss]`, `[mm:ss.f]`, `[mm:ss.ff]`, `[mm:ss.fff]`; минуты 1–3 цифры,
/// секунды 1–2. Возвращает время и байтовый индекс сразу за `]`.
fn parse_timestamp(line: &[u8], start: usize) -> Option<(i64, usize)> {
    if line.get(start) != Some(&b'[') {
        return None;
    }
    let mut index = start + 1;

    let mut minutes: i64 = 0;
    let mut digits = 0usize;
    while index < line.len() && is_digit(line[index]) && digits < 4 {
        minutes = minutes * 10 + i64::from(digit_value(line[index]));
        index += 1;
        digits += 1;
    }
    if !(1..=3).contains(&digits) {
        return None;
    }
    if line.get(index) != Some(&b':') {
        return None;
    }
    index += 1;

    let mut seconds: i64 = 0;
    digits = 0;
    while index < line.len() && is_digit(line[index]) && digits < 3 {
        seconds = seconds * 10 + i64::from(digit_value(line[index]));
        index += 1;
        digits += 1;
    }
    if !(1..=2).contains(&digits) || seconds > 59 {
        return None;
    }

    let mut fraction: i64 = 0;
    if let Some(&byte) = line.get(index) {
        if byte == b'.' || byte == b':' {
            index += 1;
            digits = 0;
            while index < line.len() && is_digit(line[index]) && digits < 4 {
                fraction = fraction * 10 + i64::from(digit_value(line[index]));
                index += 1;
                digits += 1;
            }
            if !(1..=3).contains(&digits) {
                return None;
            }
            if digits == 1 {
                fraction *= 100;
            } else if digits == 2 {
                fraction *= 10;
            }
        }
    }
    if line.get(index) != Some(&b']') {
        return None;
    }

    Some((minutes * 60_000 + seconds * 1000 + fraction, index + 1))
}

/// `[offset:N]` — сдвиг в миллисекундах, знак необязателен, пробелы допустимы.
fn parse_offset(line: &[u8], start: usize) -> Option<(i64, usize)> {
    if line.get(start) != Some(&b'[') {
        return None;
    }
    let mut index = start + 1;
    const TAG: &[u8] = b"offset";
    if index + TAG.len() > line.len() {
        return None;
    }
    for (offset, expected) in TAG.iter().enumerate() {
        if !line[index + offset].eq_ignore_ascii_case(expected) {
            return None;
        }
    }
    index += TAG.len();
    if line.get(index) != Some(&b':') {
        return None;
    }
    index += 1;
    while matches!(line.get(index), Some(&b' ') | Some(&b'\t')) {
        index += 1;
    }

    let mut negative = false;
    if let Some(&byte) = line.get(index) {
        if byte == b'+' || byte == b'-' {
            negative = byte == b'-';
            index += 1;
        }
    }
    let mut number: i64 = 0;
    let mut digits = 0usize;
    while index < line.len() && is_digit(line[index]) {
        number = number * 10 + i64::from(digit_value(line[index]));
        index += 1;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    while matches!(line.get(index), Some(&b' ') | Some(&b'\t')) {
        index += 1;
    }
    if line.get(index) != Some(&b']') {
        return None;
    }

    Some((if negative { -number } else { number }, index + 1))
}

/// Разбор LRC. Смещение применяется ко всему файлу независимо от места тега,
/// строки сортируются стабильно, поэтому повторы сохраняют исходный порядок.
pub fn parse_lyrics(source: &str) -> Lyrics {
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);

    struct RawLine {
        times: Vec<i64>,
        text: String,
    }

    let mut lyrics = Lyrics::default();
    let mut raw: Vec<RawLine> = Vec::new();

    for line in source.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let bytes = line.as_bytes();

        // Смещение ищется по всей строке: тег может стоять в любом месте файла.
        for index in 0..bytes.len() {
            if bytes[index] != b'[' {
                continue;
            }
            if let Some((value, _)) = parse_offset(bytes, index) {
                lyrics.offset = value;
                lyrics.has_offset = true;
            }
        }

        let mut times = Vec::new();
        let mut index = 0usize;
        let mut text_start = 0usize;
        while index < bytes.len() {
            if bytes[index] == b'[' {
                if let Some((time, tag_end)) = parse_timestamp(bytes, index) {
                    times.push(time);
                    index = tag_end;
                    text_start = tag_end;
                    continue;
                }
            }
            index += 1;
        }
        if !times.is_empty() {
            raw.push(RawLine {
                times,
                text: line[text_start..].to_string(),
            });
        }
    }

    for line in raw {
        for time in line.times {
            lyrics.lines.push(LyricLine {
                time: (time + lyrics.offset).max(0),
                text: line.text.clone(),
            });
        }
    }
    // `sort_by_key` стабильна: повторы остаются в исходном порядке, как и в C++.
    lyrics.lines.sort_by_key(|line| line.time);
    lyrics
}

// ---------------------------------------------------------------------------
// Пользовательский сдвиг, окно видимых строк и режим показа
// ---------------------------------------------------------------------------

/// Смещение из настроек пользователя хранится отдельно от `[offset:N]` файла:
/// файл уже применён при разборе, а этот сдвиг накладывается при показе.
pub const LYRIC_OFFSET_STEP_MS: i64 = 100;
pub const LYRIC_OFFSET_FAST_STEP_MS: i64 = 1000;
pub const LYRIC_OFFSET_LIMIT_MS: i64 = 60_000;

/// Минимум и максимум видимых строк: две строки контекста и весь экран.
pub const MIN_VISIBLE_LYRIC_LINES: usize = 3;
pub const MAX_VISIBLE_LYRIC_LINES: usize = 15;

pub fn clamp_lyric_offset(milliseconds: i64) -> i64 {
    milliseconds.clamp(-LYRIC_OFFSET_LIMIT_MS, LYRIC_OFFSET_LIMIT_MS)
}

pub fn shift_lyric_offset(current_ms: i64, delta_ms: i64) -> i64 {
    clamp_lyric_offset(current_ms + delta_ms)
}

pub fn clamp_visible_lyric_lines(count: usize) -> usize {
    count.clamp(MIN_VISIBLE_LYRIC_LINES, MAX_VISIBLE_LYRIC_LINES)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LyricsMode {
    #[default]
    Normal,
    OnlyLyrics,
    Hidden,
}

pub fn next_lyrics_mode(mode: LyricsMode) -> LyricsMode {
    match mode {
        LyricsMode::Normal => LyricsMode::OnlyLyrics,
        LyricsMode::OnlyLyrics => LyricsMode::Hidden,
        LyricsMode::Hidden => LyricsMode::Normal,
    }
}

/// Имя режима в `config.json`: строгое, свободные варианты не нужны.
pub fn lyrics_mode_name(mode: LyricsMode) -> &'static str {
    match mode {
        LyricsMode::OnlyLyrics => "lyrics",
        LyricsMode::Hidden => "hidden",
        LyricsMode::Normal => "normal",
    }
}

/// Подпись режима на экране.
pub fn lyrics_mode_label(mode: LyricsMode) -> &'static str {
    match mode {
        LyricsMode::OnlyLyrics => "TEXT ONLY",
        LyricsMode::Hidden => "TEXT HIDDEN",
        LyricsMode::Normal => "TEXT NORMAL",
    }
}

pub fn parse_lyrics_mode(text: &str) -> Option<LyricsMode> {
    match text {
        "normal" => Some(LyricsMode::Normal),
        "lyrics" => Some(LyricsMode::OnlyLyrics),
        "hidden" => Some(LyricsMode::Hidden),
        _ => None,
    }
}

/// Время строки с учётом пользовательского сдвига. Ниже нуля не опускается:
/// иначе строки до начала трека начнут перекрывать друг друга.
pub fn effective_lyric_time(line: &LyricLine, offset_ms: i64) -> i64 {
    (line.time + offset_ms).max(0)
}

/// Индекс активной строки; до первой метки активна строка 0, пустой текст —
/// `None`. Линейный поиск, как в C++: строк немного и они отсортированы.
pub fn active_lyric_index(lines: &[LyricLine], position_ms: i64, offset_ms: i64) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let mut active = 0;
    for (index, line) in lines.iter().enumerate() {
        if effective_lyric_time(line, offset_ms) <= position_ms {
            active = index;
        } else {
            break;
        }
    }
    Some(active)
}

/// Окно видимых строк: `first` включительно, `last` включительно либо `None`,
/// если показывать нечего.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LyricRange {
    pub first: usize,
    pub last: Option<usize>,
}

impl LyricRange {
    pub const EMPTY: Self = Self {
        first: 0,
        last: None,
    };

    pub fn is_empty(&self) -> bool {
        self.last.is_none()
    }

    pub fn count(&self) -> usize {
        match self.last {
            Some(last) => last - self.first + 1,
            None => 0,
        }
    }
}

impl Default for LyricRange {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Окно из `visible_lines` строк вокруг активной. Окно прижимается к краям,
/// поэтому у первой и последней строки оно не уезжает за пределы среза.
pub fn visible_lyric_range(active: usize, visible_lines: usize, total_lines: usize) -> LyricRange {
    if total_lines == 0 || active >= total_lines {
        return LyricRange::EMPTY;
    }
    let count = visible_lines.clamp(1, total_lines);
    let before = (count - 1) / 2;
    let first = active.saturating_sub(before).min(total_lines - count);
    LyricRange {
        first,
        last: Some(first + count - 1),
    }
}

// ---------------------------------------------------------------------------
// Запись LRC и редактор таймкодов
// ---------------------------------------------------------------------------

/// Миллисекунды в метку `[mm:ss.mmm]`: точность сохраняется полностью,
/// `[offset:N]` в файл не пишется — смещения уже входят в сами метки.
pub fn format_lrc_timestamp(milliseconds: i64) -> String {
    let clamped = milliseconds.max(0);
    let minutes = clamped / 60_000;
    let seconds = (clamped / 1000) % 60;
    let millis = clamped % 1000;
    format!("[{minutes:02}:{seconds:02}.{millis:03}]")
}

pub fn write_lyrics(lyrics: &Lyrics) -> String {
    let mut result = String::new();
    for line in &lyrics.lines {
        result.push_str(&format_lrc_timestamp(line.time));
        result.push_str(&line.text);
        result.push('\n');
    }
    result
}

/// Ставит время строке и восстанавливает порядок. Возвращает новый индекс
/// строки: после сортировки он может отличаться от исходного, и редактор обязан
/// это учесть. Индекс вне диапазона возвращается как есть.
pub fn set_lyric_time(lines: &mut Vec<LyricLine>, index: usize, time_ms: i64) -> usize {
    if index >= lines.len() {
        return index;
    }
    lines[index].time = time_ms.max(0);

    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&line| lines[line].time);

    let mut sorted = Vec::with_capacity(lines.len());
    let mut position = index;
    for (step, &original) in order.iter().enumerate() {
        if original == index {
            position = step;
        }
        sorted.push(lines[original].clone());
    }
    *lines = sorted;
    position
}

/// Запекание пользовательского сдвига в метки: тот же сдвиг и то же ограничение
/// нулём, что и при показе, поэтому порядок строк не меняется.
pub fn bake_lyric_offset(lines: &mut [LyricLine], offset_ms: i64) {
    if offset_ms == 0 {
        return;
    }
    for line in lines {
        line.time = (line.time + offset_ms).max(0);
    }
}

/// Сдвиг для экрана: `0.0s`, `+0.3s`, `-1.2s` — одна десятая секунды.
pub fn format_lyric_offset(milliseconds: i64) -> String {
    let value = clamp_lyric_offset(milliseconds);
    // Доли меньше десятых не показываются: иначе ноль превращался бы в `-0.0s`.
    if (-100..100).contains(&value) {
        return "0.0s".to_string();
    }
    let negative = value < 0;
    let absolute = value.abs();
    let mut result = String::new();
    result.push(if negative { '-' } else { '+' });
    result.push_str(&(absolute / 1000).to_string());
    result.push('.');
    result.push(char::from(b'0' + ((absolute % 1000) / 100) as u8));
    result.push('s');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(time: i64, text: &str) -> LyricLine {
        LyricLine {
            time,
            text: text.to_string(),
        }
    }

    #[test]
    fn parse_timestamp_formats() {
        let lyrics = parse_lyrics(
            "[00:12]seconds\n\
             [00:13.5]tenths\n\
             [00:14.25]hundredths\n\
             [00:15.125]milliseconds\n\
             [01:02:50]colon fraction\n\
             [2:03]short minutes\n",
        );

        assert_eq!(lyrics.lines.len(), 6);
        assert_eq!(lyrics.lines[0].time, 12_000);
        assert_eq!(lyrics.lines[1].time, 13_500);
        assert_eq!(lyrics.lines[2].time, 14_250);
        assert_eq!(lyrics.lines[3].time, 15_125);
        assert_eq!(lyrics.lines[4].time, 62_500);
        assert_eq!(lyrics.lines[5].time, 123_000);
        assert_eq!(lyrics.lines[4].text, "colon fraction");
    }

    #[test]
    fn offset_applies_to_whole_file() {
        let lyrics = parse_lyrics("[00:01.00]first\n[offset:-500]\n[00:02.00]second\n");
        assert!(lyrics.has_offset);
        assert_eq!(lyrics.offset, -500);
        assert_eq!(lyrics.lines[0].time, 500);
        assert_eq!(lyrics.lines[1].time, 1500);
    }

    #[test]
    fn offset_clamps_at_zero() {
        let lyrics = parse_lyrics("[offset:-9999]\n[00:01.00]x\n");
        assert_eq!(lyrics.lines.len(), 1);
        assert_eq!(lyrics.lines[0].time, 0);
    }

    #[test]
    fn multiple_tags_duplicate_line() {
        let lyrics = parse_lyrics("[00:10.00][00:20.00]chorus\n");
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].time, 10_000);
        assert_eq!(lyrics.lines[1].time, 20_000);
        assert_eq!(lyrics.lines[0].text, "chorus");
        assert_eq!(lyrics.lines[1].text, "chorus");
    }

    #[test]
    fn sorted_and_stable() {
        let lyrics = parse_lyrics("[00:05.00]b\n[00:01.00]a\n[00:05.00]c\n");
        assert_eq!(lyrics.lines.len(), 3);
        assert_eq!(lyrics.lines[0].time, 1000);
        assert_eq!(lyrics.lines[0].text, "a");
        assert_eq!(lyrics.lines[1].time, 5000);
        assert_eq!(lyrics.lines[1].text, "b");
        assert_eq!(lyrics.lines[2].text, "c");
    }

    #[test]
    fn strips_bom_and_crlf() {
        let lyrics = parse_lyrics("\u{FEFF}[00:01.00]one\r\n[00:02.00]two\r\n");
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].text, "one");
        assert_eq!(lyrics.lines[1].text, "two");
    }

    #[test]
    fn ignores_metadata_and_plain_text() {
        let lyrics = parse_lyrics("[ti:Title]\n[ar:Artist]\nplain line\n[00:03.00]real\n");
        assert_eq!(lyrics.lines.len(), 1);
        assert_eq!(lyrics.lines[0].time, 3000);
    }

    #[test]
    fn empty_text_is_kept() {
        let lyrics = parse_lyrics("[00:04.00]\n");
        assert_eq!(lyrics.lines.len(), 1);
        assert_eq!(lyrics.lines[0].text, "");
    }

    #[test]
    fn offset_shifts_in_steps_and_clamps() {
        assert_eq!(shift_lyric_offset(0, LYRIC_OFFSET_STEP_MS), 100);
        assert_eq!(shift_lyric_offset(0, -LYRIC_OFFSET_STEP_MS), -100);
        assert_eq!(shift_lyric_offset(0, LYRIC_OFFSET_FAST_STEP_MS), 1000);
        assert_eq!(shift_lyric_offset(59_500, 1000), LYRIC_OFFSET_LIMIT_MS);
        assert_eq!(shift_lyric_offset(-59_500, -1000), -LYRIC_OFFSET_LIMIT_MS);
        assert_eq!(shift_lyric_offset(-10, 5), -5);
    }

    #[test]
    fn offset_is_shown_in_tenths() {
        assert_eq!(format_lyric_offset(0), "0.0s");
        assert_eq!(format_lyric_offset(300), "+0.3s");
        assert_eq!(format_lyric_offset(-1200), "-1.2s");
        assert_eq!(format_lyric_offset(1234), "+1.2s");
        assert_eq!(format_lyric_offset(-50), "0.0s");
        assert_eq!(format_lyric_offset(999_999), "+60.0s"); // показ тоже ограничен
    }

    #[test]
    fn active_line_respects_user_offset() {
        let lyrics = parse_lyrics("[00:10.00]a\n[00:20.00]b\n[00:30.00]c\n");
        assert_eq!(active_lyric_index(&lyrics.lines, 5000, 0), Some(0));
        assert_eq!(active_lyric_index(&lyrics.lines, 25_000, 0), Some(1));
        assert_eq!(active_lyric_index(&lyrics.lines, 25_000, 10_000), Some(0));
        assert_eq!(active_lyric_index(&lyrics.lines, 25_000, -10_000), Some(2));
        assert_eq!(active_lyric_index(&lyrics.lines, 0, -60_000), Some(2));
        assert_eq!(active_lyric_index(&[], 0, 0), None);
    }

    #[test]
    fn visible_range_is_centered_and_clamped() {
        let range = visible_lyric_range(5, 3, 10);
        assert_eq!(range.first, 4);
        assert_eq!(range.last, Some(6));
        assert_eq!(range.count(), 3);

        let range = visible_lyric_range(0, 5, 10);
        assert_eq!(range.first, 0);
        assert_eq!(range.last, Some(4));

        let range = visible_lyric_range(9, 5, 10);
        assert_eq!(range.first, 5);
        assert_eq!(range.last, Some(9));

        let range = visible_lyric_range(0, 15, 4);
        assert_eq!(range.first, 0);
        assert_eq!(range.last, Some(3));

        assert!(visible_lyric_range(0, 9, 0).is_empty());
        assert!(visible_lyric_range(10, 9, 10).is_empty());
        assert_eq!(clamp_visible_lyric_lines(1), 3);
        assert_eq!(clamp_visible_lyric_lines(9), 9);
        assert_eq!(clamp_visible_lyric_lines(99), 15);
    }

    #[test]
    fn mode_cycles() {
        assert_eq!(next_lyrics_mode(LyricsMode::Normal), LyricsMode::OnlyLyrics);
        assert_eq!(next_lyrics_mode(LyricsMode::OnlyLyrics), LyricsMode::Hidden);
        assert_eq!(next_lyrics_mode(LyricsMode::Hidden), LyricsMode::Normal);
        assert_eq!(lyrics_mode_name(LyricsMode::OnlyLyrics), "lyrics");
        assert_eq!(lyrics_mode_label(LyricsMode::Hidden), "TEXT HIDDEN");
        assert_eq!(parse_lyrics_mode("hidden"), Some(LyricsMode::Hidden));
        assert_eq!(parse_lyrics_mode("nope"), None);
    }

    #[test]
    fn writer_roundtrips() {
        let source = Lyrics {
            lines: vec![line(0, "start"), line(61_234, "later"), line(123_456, "")],
            offset: 0,
            has_offset: false,
        };
        let text = write_lyrics(&source);
        assert_eq!(text, "[00:00.000]start\n[01:01.234]later\n[02:03.456]\n");

        let parsed = parse_lyrics(&text);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[1].time, 61_234);
        assert_eq!(parsed.lines[1].text, "later");
        assert_eq!(parsed.lines[2].text, "");

        // `[offset:N]` файла уже входит в метки: писатель его не дублирует.
        let shifted = parse_lyrics("[offset:-500]\n[00:01.00]x\n");
        assert_eq!(write_lyrics(&shifted), "[00:00.500]x\n");
    }

    #[test]
    fn editor_keeps_lines_sorted() {
        let mut lines = vec![line(1000, "a"), line(2000, "b"), line(3000, "c")];
        let index = set_lyric_time(&mut lines, 0, 2500);
        assert_eq!(index, 1);
        assert_eq!(lines[0].text, "b");
        assert_eq!(lines[1].time, 2500);
        assert_eq!(lines[2].text, "c");

        let index = set_lyric_time(&mut lines, 2, -50);
        assert_eq!(index, 0);
        assert_eq!(lines[0].time, 0);
        assert_eq!(lines[1].text, "b");

        assert_eq!(set_lyric_time(&mut lines, 99, 500), 99);
    }

    #[test]
    fn bake_offset_keeps_order_and_clamps() {
        let mut lines = vec![line(0, "a"), line(1000, "b"), line(5000, "c")];
        bake_lyric_offset(&mut lines, 300);
        assert_eq!(lines[0].time, 300);
        assert_eq!(lines[1].time, 1300);
        assert_eq!(lines[2].time, 5300);

        bake_lyric_offset(&mut lines, -1000);
        assert_eq!(lines[0].time, 0);
        assert_eq!(lines[1].time, 300);
        assert_eq!(lines[2].time, 4300);

        bake_lyric_offset(&mut lines, 0); // нулевой сдвиг ничего не меняет
        assert_eq!(lines[2].time, 4300);
    }
}
