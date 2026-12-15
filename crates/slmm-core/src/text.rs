//! Текст в терминале: ширина знака в ячейках, обрезка и перенос по ячейкам,
//! а не по байтам. Плюс мелкие ASCII-помощники для разборщиков.
//!
//! Переписано с `src/core/text.h`. Таблицы ширины из C++ заменены на
//! `unicode-width`: значения совпадают на обычных знаках, но для эмодзи и CJK
//! таблицы могли расходиться — см. `reRust.md` §6.2.

use unicode_width::UnicodeWidthChar;

/// Один декодированный знак UTF-8 вместе с его длиной в байтах.
///
/// Битый вход не считается ошибкой разбора: как и в C++, он превращается в
/// `U+FFFD` шириной в один байт, чтобы вызывающий код мог идти дальше.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rune {
    pub code: char,
    pub bytes: usize,
    pub valid: bool,
}

/// Разбирает один знак начиная с байтового индекса.
///
/// Индекс за концом строки даёт `U+FFFD` с `bytes == 0`: вызывающий цикл должен
/// продвигаться сам, иначе получится вечный цикл.
pub fn decode_rune(text: &str, index: usize) -> Rune {
    const REPLACEMENT: char = '\u{FFFD}';
    let invalid = Rune {
        code: REPLACEMENT,
        bytes: 1,
        valid: false,
    };

    let bytes = text.as_bytes();
    if index >= bytes.len() {
        return Rune {
            code: REPLACEMENT,
            bytes: 0,
            valid: false,
        };
    }

    let lead = bytes[index];
    if lead < 0x80 {
        return Rune {
            code: lead as char,
            bytes: 1,
            valid: true,
        };
    }

    let (extra, mut code, minimum): (usize, u32, u32) = if lead & 0xE0 == 0xC0 {
        (1, u32::from(lead & 0x1F), 0x80)
    } else if lead & 0xF0 == 0xE0 {
        (2, u32::from(lead & 0x0F), 0x800)
    } else if lead & 0xF8 == 0xF0 {
        (3, u32::from(lead & 0x07), 0x1_0000)
    } else {
        return invalid;
    };

    for step in 1..=extra {
        let Some(next) = bytes.get(index + step).copied() else {
            return invalid;
        };
        if next & 0xC0 != 0x80 {
            return invalid;
        }
        code = (code << 6) | u32::from(next & 0x3F);
    }

    if code < minimum || code > 0x10FFFF || (0xD800..=0xDFFF).contains(&code) {
        return invalid;
    }

    Rune {
        code: char::from_u32(code).unwrap_or(REPLACEMENT),
        bytes: extra + 1,
        valid: true,
    }
}

/// Ширина знака: `0` — не занимает ячейку, `1` — обычный, `2` — широкий,
/// `-1` — управляющий (места не занимает, но и печатать его нельзя).
pub fn rune_width(code: char) -> i32 {
    let value = code as u32;
    if value == 0 {
        return 0;
    }
    if value < 32 || (0x7F..0xA0).contains(&value) {
        return -1;
    }
    match code.width() {
        Some(width) => width.min(2) as i32,
        None => 0,
    }
}

/// Ширина строки в ячейках терминала. Управляющие символы не занимают места.
pub fn text_width(text: &str) -> usize {
    let mut width = 0usize;
    let mut index = 0usize;
    while index < text.len() {
        let rune = decode_rune(text, index);
        width += rune_width(rune.code).max(0) as usize;
        index += rune.bytes.max(1);
    }
    width
}

/// Байтовый индекс, после которого ширина не превышает `cells`.
///
/// Комбинирующие знаки и ZWJ не отрываются от базового символа: строка никогда
/// не разрежется посреди графемы.
pub fn cut_index(text: &str, cells: usize) -> usize {
    let mut index = 0usize;
    let mut width = 0usize;
    while index < text.len() {
        let rune = decode_rune(text, index);
        let rune_cells = rune_width(rune.code).max(0) as usize;
        if width + rune_cells > cells {
            break;
        }
        width += rune_cells;
        index += rune.bytes.max(1);
    }
    while index < text.len() {
        let rune = decode_rune(text, index);
        if rune.code != '\u{200D}' && rune_width(rune.code) != 0 {
            break;
        }
        index += rune.bytes.max(1);
    }
    index
}

/// Префикс не шире `cells` ячеек.
pub fn utf8_prefix(text: &str, cells: usize) -> &str {
    &text[..cut_index(text, cells)]
}

/// Кодирует один знак в буфер. Обратная к [`decode_rune`] операция: нужна
/// сборщикам текста по клеткам, чтобы знак рамки вернулся целым, а не байтами.
pub fn append_rune(out: &mut String, code: char) {
    let mut buffer = [0u8; 4];
    out.push_str(code.encode_utf8(&mut buffer));
}

/// Один знак как строка.
pub fn encode_rune(code: char) -> String {
    let mut result = String::new();
    append_rune(&mut result, code);
    result
}

/// Повтор глифа `cells` раз: рамки и полосы собраны из многобайтных знаков,
/// поэтому повторять нужно глиф, а не байт.
pub fn glyph_run(glyph: &str, cells: usize) -> String {
    if cells == 0 || glyph.is_empty() {
        return String::new();
    }
    let mut result = String::with_capacity(glyph.len() * cells);
    for _ in 0..cells {
        result.push_str(glyph);
    }
    result
}

/// Обрезка до `cells` ячеек с точкой в конце, если текст не влез.
pub fn clip(text: &str, cells: usize) -> String {
    if cells == 0 {
        return String::new();
    }
    if text_width(text) <= cells {
        return text.to_string();
    }
    if cells == 1 {
        return ".".to_string();
    }
    let mut result = text[..cut_index(text, cells - 1)]
        .trim_end_matches(' ')
        .to_string();
    result.push('.');
    result
}

/// Строка ровно из `cells` ячеек: обрезка по ширине и дополнение пробелами.
/// Панели с рамкой печатаются отрезками фиксированной ширины, иначе рамка съезжает.
pub fn pad_cells(text: &str, cells: usize) -> String {
    if cells == 0 {
        return String::new();
    }
    let mut result = clip(text, cells);
    let padding = cells.saturating_sub(text_width(&result));
    result.extend(std::iter::repeat_n(' ', padding));
    result
}

/// Текст по центру отрезка в `cells` ячеек: слева на одну ячейку больше, если
/// остаток нечётный. Длинный текст обрезается так же, как [`pad_cells`].
pub fn center_cells(text: &str, cells: usize) -> String {
    if cells == 0 {
        return String::new();
    }
    let value = clip(text, cells);
    let slack = cells.saturating_sub(text_width(&value));
    let left = slack / 2;
    let mut result = String::with_capacity(value.len() + slack);
    result.extend(std::iter::repeat_n(' ', left));
    result.push_str(&value);
    result.extend(std::iter::repeat_n(' ', slack - left));
    result
}

/// Перенос по ячейкам с разрывом по последнему пробелу, если он не в начале
/// строки. Хвост сверх `max_lines` обрезается точкой.
pub fn wrap(text: &str, cells: usize, max_lines: usize) -> Vec<String> {
    let mut result = Vec::new();
    if cells == 0 || max_lines == 0 {
        return result;
    }

    let mut remaining = text;
    while !remaining.is_empty() {
        if text_width(remaining) <= cells {
            result.push(clip(remaining, cells));
            break;
        }
        if result.len() + 1 >= max_lines {
            result.push(clip(remaining, cells));
            break;
        }
        let mut cut = cut_index(remaining, cells);
        if cut == 0 {
            cut = decode_rune(remaining, 0).bytes.max(1);
        }
        // Перенос по последнему пробелу, если он не в самом начале строки.
        if let Some(space) = remaining[..cut].rfind(' ') {
            if space > 0 && text_width(&remaining[..space]) >= cells / 2 {
                cut = space;
            }
        }
        result.push(remaining[..cut].trim_end_matches(' ').to_string());
        let mut next = cut;
        while next < remaining.len() && remaining.as_bytes()[next] == b' ' {
            next += 1;
        }
        remaining = &remaining[next..];
    }
    if result.is_empty() {
        result.push(String::new());
    }
    result
}

/// Заглавные для ASCII-букв: название трека печатается капсом, как и остальная
/// статика. Кириллица и буквы с диакритикой остаются как в имени файла.
pub fn to_upper_ascii(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect()
}

fn append_two_digits(out: &mut String, value: u64) {
    out.push(char::from(b'0' + (value / 10 % 10) as u8));
    out.push(char::from(b'0' + (value % 10) as u8));
}

/// `M:SS` без часов: компактный формат для списков.
pub fn format_time(milliseconds: i64) -> String {
    let seconds = (milliseconds.max(0) / 1000) as u64;
    let mut result = (seconds / 60).to_string();
    result.push(':');
    append_two_digits(&mut result, seconds % 60);
    result
}

/// Время для интерфейса: до часа — `M:SS`, начиная с часа — `H:MM:SS`.
/// Длинные записи не превращаются в «125:40», по которому не видно часов.
pub fn format_clock(milliseconds: i64) -> String {
    let total = (milliseconds.max(0) / 1000) as u64;
    let hours = total / 3600;
    let minutes = (total / 60) % 60;
    let seconds = total % 60;
    let mut result = String::new();
    if hours > 0 {
        result.push_str(&hours.to_string());
        result.push(':');
        append_two_digits(&mut result, minutes);
    } else {
        result.push_str(&minutes.to_string());
    }
    result.push(':');
    append_two_digits(&mut result, seconds);
    result
}

pub(crate) fn is_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

pub(crate) fn digit_value(byte: u8) -> u32 {
    u32::from(byte - b'0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_width_counts_terminal_cells() {
        assert_eq!(text_width(""), 0);
        assert_eq!(text_width("abc"), 3);
        assert_eq!(text_width("привет"), 6); // кириллица — одна ячейка
        assert_eq!(text_width("日本語"), 6); // CJK — две ячейки
        assert_eq!(text_width("e\u{301}"), 1); // e + комбинирующий акут
        assert_eq!(text_width("🙂"), 2); // эмодзи U+1F642
    }

    #[test]
    fn clip_keeps_requested_width() {
        assert_eq!(clip("hello", 5), "hello");
        assert_eq!(clip("hello", 6), "hello");
        assert_eq!(clip("hello", 4), "hel.");
        assert_eq!(clip("hello", 1), ".");
        assert_eq!(clip("hello", 0), "");
        assert_eq!(clip("", 3), "");
        assert_eq!(clip("日本語", 4), "日.");
    }

    #[test]
    fn upper_ascii_capitalizes_only_latin() {
        assert_eq!(to_upper_ascii("first light"), "FIRST LIGHT");
        assert_eq!(to_upper_ascii("Привет Ω"), "Привет Ω"); // остальное — как в имени файла
        assert_eq!(to_upper_ascii(""), "");
    }

    #[test]
    fn wrap_breaks_on_spaces() {
        let lines = wrap("hello world", 5, 2);
        assert_eq!(lines, vec!["hello", "world"]);
    }

    #[test]
    fn wrap_truncates_long_word() {
        let lines = wrap("abcdefgh", 3, 2);
        assert_eq!(lines, vec!["abc", "de."]);
    }

    #[test]
    fn wrap_handles_wide_characters() {
        let lines = wrap("日本語", 2, 3);
        assert_eq!(lines, vec!["日", "本", "語"]);
    }

    #[test]
    fn wrap_guards_zero_sizes() {
        assert!(wrap("abc", 0, 2).is_empty());
        assert!(wrap("abc", 3, 0).is_empty());
    }

    #[test]
    fn clock_adds_hours_for_long_tracks() {
        assert_eq!(format_clock(0), "0:00");
        assert_eq!(format_clock(999), "0:00"); // миллисекунды отбрасываются
        assert_eq!(format_clock(1000), "0:01");
        assert_eq!(format_clock(65_000), "1:05");
        assert_eq!(format_clock(3_599_999), "59:59"); // ещё меньше часа
        assert_eq!(format_clock(3_600_000), "1:00:00"); // ровно час
        assert_eq!(format_clock(3_723_000), "1:02:03");
        assert_eq!(format_clock(-5000), "0:00");
    }

    #[test]
    fn short_time_has_no_hours() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(125_400), "2:05");
        assert_eq!(format_time(-1000), "0:00");
        assert_eq!(format_time(7_320_000), "122:00");
    }

    #[test]
    fn helpers_pad_center_and_repeat_glyphs() {
        assert_eq!(pad_cells("abc", 5), "abc  ");
        assert_eq!(text_width(&pad_cells("abc", 5)), 5);
        assert_eq!(pad_cells("abcdef", 4), "abc.");
        assert_eq!(pad_cells("日本語", 4), "日. "); // обрезанный знак + точка + пробел
        assert_eq!(pad_cells("", 3), "   ");
        assert_eq!(pad_cells("abc", 0), "");

        assert_eq!(center_cells("abc", 7), "  abc  ");
        assert_eq!(text_width(&center_cells("abc", 8)), 8);
        assert_eq!(center_cells("abcdef", 4), "abc.");
        assert_eq!(center_cells("", 2), "  ");

        assert_eq!(glyph_run("─", 3), "───");
        assert_eq!(text_width(&glyph_run("─", 3)), 3);
        assert_eq!(glyph_run("", 4), "");
        assert_eq!(glyph_run("ab", 2), "abab");
        assert_eq!(text_width(&glyph_run(&encode_rune('\u{2591}'), 6)), 6);
    }

    #[test]
    fn decode_rune_reads_utf8_and_marks_broken_bytes() {
        let rune = decode_rune("я", 0);
        assert!(rune.valid);
        assert_eq!(rune.code, 'я');
        assert_eq!(rune.bytes, 2);

        let broken = decode_rune("я", 1); // продолжение без ведущего байта
        assert!(!broken.valid);
        assert_eq!(broken.code, '\u{FFFD}');
        assert_eq!(broken.bytes, 1);

        let tail = decode_rune("a", 1);
        assert!(!tail.valid);
        assert_eq!(tail.bytes, 0);
    }

    #[test]
    fn rune_width_separates_control_from_combining() {
        assert_eq!(rune_width('\0'), 0);
        assert_eq!(rune_width('\n'), -1);
        assert_eq!(rune_width('\u{301}'), 0);
        assert_eq!(rune_width('a'), 1);
        assert_eq!(rune_width('日'), 2);
    }
}
