//! ASCII-арт: загрузка из текста, обрезка пустых полей и уменьшение усреднением
//! яркости по блоку клеток. Знаки хранятся символами, а не байтами: лесенка
//! «░▒▓█» и кириллица в файле пользователя иначе разбивались бы на куски.
//!
//! Файл может содержать несколько кадров: строка из `@FRAME@` делит его на кадры.
//! Один кадр — неподвижная обложка, несколько — анимация. Кадры могут быть
//! разного размера: каждый обрезается и растягивается сам по себе.
//!
//! Порт `src/core/art.h`.

use crate::text::{decode_rune, rune_width};

/// Яркость знака лесенки в долях от самого светлого: нужна и для усреднения при
/// уменьшении, и для подбора тона при отрисовке. Редкий знак считается серым,
/// чтобы лесенка не рвалась на символах, которых здесь нет.
pub fn art_luminance(code: char) -> f64 {
    const TABLE: [(char, f64); 17] = [
        ('.', 0.12),
        ('\u{00B7}', 0.16),
        (':', 0.26),
        ('\u{2591}', 0.30),
        ('-', 0.34),
        ('_', 0.34),
        ('=', 0.46),
        ('\u{2592}', 0.52),
        ('+', 0.56),
        ('^', 0.58),
        ('*', 0.62),
        ('&', 0.68),
        ('\u{2593}', 0.74),
        ('#', 0.80),
        ('%', 0.86),
        ('@', 0.92),
        ('\u{2588}', 1.00),
    ];
    for (symbol, level) in TABLE {
        if symbol == code {
            return level;
        }
    }
    if matches!(code, ' ' | '\u{00A0}' | '\u{3000}') {
        return 0.0;
    }
    if code.is_ascii_uppercase() || code.is_ascii_digit() {
        return 0.78;
    }
    if code.is_ascii_lowercase() {
        return 0.60;
    }
    if (code as u32) < 32 {
        return 0.0;
    }
    0.55
}

/// Тон клетки для отрисовки обложки: `-1` — пусто, `0..=2` — затемнённый,
/// обычный, яркий. Три уровня держат объём, не требуя настроенной темы.
pub fn art_shade(code: char) -> i32 {
    let level = art_luminance(code);
    if level <= 0.0 {
        return -1;
    }
    if level < 0.40 {
        0
    } else if level < 0.70 {
        1
    } else {
        2
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Frame {
    rows: Vec<Vec<char>>,
    /// Знаки кадра в порядке яркости.
    ramp: Vec<char>,
    width: usize,
}

/// Разобранный арт: один или несколько кадров, каждый уже обрезан по полям.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AsciiArt {
    frames: Vec<Frame>,
}

impl AsciiArt {
    /// Строка-разделитель кадров. В самом арте её не встретить случайно.
    pub const FRAME_MARK: &'static str = "@FRAME@";

    /// Обрезает пустые поля сверху, снизу и по краям в каждом кадре.
    /// Возвращает `false`, если годных кадров не осталось.
    pub fn load_from_text(&mut self, text: &str) -> bool {
        self.frames.clear();

        let mut block = String::new();
        for line in text.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if Self::is_frame_mark(line) {
                self.add_frame(&block);
                block.clear();
            } else {
                block.push_str(line);
                block.push('\n');
            }
        }
        self.add_frame(&block);
        !self.frames.is_empty()
    }

    /// Готовит арт из текста; негодный текст даёт `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut art = Self::default();
        art.load_from_text(text).then_some(art)
    }

    pub fn empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Размер первого кадра: по нему экран решает, влезает ли обложка.
    pub fn width(&self) -> i32 {
        self.frames.first().map_or(0, |frame| frame.width as i32)
    }

    pub fn height(&self) -> i32 {
        self.frames
            .first()
            .map_or(0, |frame| frame.rows.len() as i32)
    }

    pub fn frame_count(&self) -> i32 {
        self.frames.len() as i32
    }

    /// Уменьшение усреднением яркости: каждой клетке результата соответствует
    /// блок исходных, из него берётся средний тон и ближайший к нему знак
    /// лесенки. Арт, который влезает целиком, копируется знак в знак — только так
    /// обложка остаётся резкой. Увеличения нет: оно размывает картинку.
    pub fn scaled(&self, max_width: i32, max_height: i32) -> Vec<String> {
        self.scaled_frame(0, max_width, max_height)
    }

    /// Арт ровно на `width`×`height` клеток, без сохранения пропорций: обложка
    /// занимает всю панель, а не оставляет поля по краям. Уменьшение берёт
    /// средний тон блока, увеличение повторяет ближайшую клетку — знак в знак.
    pub fn stretched(&self, width: i32, height: i32) -> Vec<String> {
        self.stretched_frame(0, width, height)
    }

    /// То же для кадра анимации; индекс вне диапазона даёт пустой результат.
    pub fn scaled_frame(&self, index: usize, max_width: i32, max_height: i32) -> Vec<String> {
        let Some(frame) = self.frames.get(index) else {
            return Vec::new();
        };
        if frame.rows.is_empty() || max_width <= 0 || max_height <= 0 {
            return Vec::new();
        }

        let source_width = frame.width as i32;
        let source_height = frame.rows.len() as i32;
        let scale = 1.0_f64
            .min(f64::from(max_width) / f64::from(source_width))
            .min(f64::from(max_height) / f64::from(source_height));
        let width = ((f64::from(source_width) * scale).round() as i32).clamp(1, source_width);
        let height = ((f64::from(source_height) * scale).round() as i32).clamp(1, source_height);
        let copy_cells = width == source_width && height == source_height;

        let mut result = Vec::with_capacity(height as usize);
        for y in 0..height {
            let y0 = y * source_height / height;
            let y1 = block_end(y, y0, source_height, height);
            let mut row = String::new();
            for x in 0..width {
                let x0 = x * source_width / width;
                let x1 = block_end(x, x0, source_width, width);
                row.push(if copy_cells {
                    row_cell(frame, y, x)
                } else {
                    block_cell(frame, y0, y1, x0, x1)
                });
            }
            result.push(row);
        }
        result
    }

    pub fn stretched_frame(&self, index: usize, width: i32, height: i32) -> Vec<String> {
        let Some(frame) = self.frames.get(index) else {
            return Vec::new();
        };
        if frame.rows.is_empty() || width <= 0 || height <= 0 {
            return Vec::new();
        }

        let source_width = frame.width as i32;
        let source_height = frame.rows.len() as i32;
        let mut result = Vec::with_capacity(height as usize);
        for y in 0..height {
            let y0 = y * source_height / height;
            let y1 = block_end(y, y0, source_height, height);
            let mut row = String::new();
            for x in 0..width {
                let x0 = x * source_width / width;
                let x1 = block_end(x, x0, source_width, width);
                row.push(if x1 - x0 <= 1 && y1 - y0 <= 1 {
                    row_cell(frame, y0, x0)
                } else {
                    block_cell(frame, y0, y1, x0, x1)
                });
            }
            result.push(row);
        }
        result
    }

    fn is_frame_mark(line: &str) -> bool {
        line.trim_matches([' ', '\t']) == Self::FRAME_MARK
    }

    fn add_frame(&mut self, text: &str) {
        if let Some(frame) = parse_frame(text) {
            self.frames.push(frame);
        }
    }
}

/// Разбирает один кадр: режет на строки, отбрасывает пустые поля и собирает
/// лесенку знаков. Пустой кадр (например, между двумя разделителями) не
/// добавляется вовсе, поэтому анимация не мигает пустотой.
fn parse_frame(text: &str) -> Option<Frame> {
    let mut source: Vec<Vec<char>> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut cells = Vec::new();
        let mut index = 0;
        while index < line.len() {
            let rune = decode_rune(line, index);
            index += rune.bytes.max(1);
            // Комбинирующие знаки и управляющие клетку не занимают.
            if rune_width(rune.code) <= 0 {
                continue;
            }
            cells.push(rune.code);
        }
        source.push(cells);
    }

    let blank = |cells: &[char]| cells.iter().all(|&code| art_luminance(code) <= 0.0);

    let mut top = 0usize;
    let mut bottom = source.len();
    while top < bottom && blank(&source[top]) {
        top += 1;
    }
    while bottom > top && blank(&source[bottom - 1]) {
        bottom -= 1;
    }
    if top == bottom {
        return None;
    }

    let mut left: Option<usize> = None;
    let mut right = 0usize;
    for cells in &source[top..bottom] {
        for (x, &code) in cells.iter().enumerate() {
            if art_luminance(code) <= 0.0 {
                continue;
            }
            left = Some(left.map_or(x, |value| value.min(x)));
            right = right.max(x);
        }
    }
    let left = left?;

    let mut frame = Frame {
        rows: Vec::new(),
        ramp: Vec::new(),
        width: 0,
    };
    for cells in &source[top..bottom] {
        let start = left.min(cells.len());
        let end = (right + 1).min(cells.len());
        let mut row: Vec<char> = cells[start.min(end)..end].to_vec();
        row.resize(right - left + 1, ' ');
        for &code in &row {
            if art_luminance(code) <= 0.0 {
                continue;
            }
            if !frame.ramp.contains(&code) {
                frame.ramp.push(code);
            }
        }
        frame.rows.push(row);
    }

    // Лесенка из знаков самого кадра: уменьшение возвращает знак ближайшей
    // яркости именно из неё, поэтому чужой набор символов не подменяется своим.
    frame.ramp.sort_by(|a, b| {
        art_luminance(*a)
            .total_cmp(&art_luminance(*b))
            .then(a.cmp(b))
    });

    frame.width = frame.rows.iter().map(Vec::len).max().unwrap_or(0);
    (frame.width > 0).then_some(frame)
}

fn block_end(index: i32, start: i32, source: i32, target: i32) -> i32 {
    let end = (i64::from(index) + 1) * i64::from(source) / i64::from(target);
    (start + 1).max(end as i32)
}

fn row_cell(frame: &Frame, y: i32, x: i32) -> char {
    frame
        .rows
        .get(y as usize)
        .and_then(|row| row.get(x as usize))
        .copied()
        .unwrap_or(' ')
}

fn block_cell(frame: &Frame, y0: i32, y1: i32, x0: i32, x1: i32) -> char {
    let mut sum = 0.0_f64;
    let mut count = 0u32;
    let mut y = y0.max(0);
    while y < y1 && (y as usize) < frame.rows.len() {
        for x in x0..x1 {
            sum += art_luminance(row_cell(frame, y, x));
            count += 1;
        }
        y += 1;
    }
    if count == 0 {
        return ' ';
    }
    quantize(frame, sum / f64::from(count))
}

fn quantize(frame: &Frame, level: f64) -> char {
    let Some(&first) = frame.ramp.first() else {
        return if level <= 0.0 { ' ' } else { '#' };
    };
    // Вдвое темнее самого светлого знака лесенки — уже пустая клетка.
    if level < art_luminance(first) * 0.5 {
        return ' ';
    }
    let mut best = first;
    let mut best_gap = (art_luminance(best) - level).abs();
    for &code in &frame.ramp {
        let gap = (art_luminance(code) - level).abs();
        if gap < best_gap {
            best_gap = gap;
            best = code;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::text_width;

    #[test]
    fn trims_borders() {
        let art = AsciiArt::parse("\n   \n  ##  \n #..# \n   \n").expect("арт разбирается");
        let scaled = art.scaled(4, 2);
        assert_eq!(scaled, vec![" ## ", "#..#"]);
    }

    #[test]
    fn rejects_blank_input() {
        let mut art = AsciiArt::default();
        assert!(!art.load_from_text("\n   \n\t\n"));
        assert!(art.empty());
        assert_eq!(AsciiArt::parse("\n \n"), None);
    }

    #[test]
    fn loads_animation_frames() {
        let art = AsciiArt::parse("ab\ncd\n@FRAME@\nef\ngh\n").expect("арт разбирается");
        assert_eq!(art.frame_count(), 2);
        assert_eq!(art.width(), 2);
        assert_eq!(art.height(), 2);
        let first = art.stretched_frame(0, 4, 2);
        let second = art.stretched_frame(1, 4, 2);
        assert_eq!(first[0], "aabb");
        assert_eq!(second[0], "eeff");
        assert!(art.stretched_frame(2, 4, 2).is_empty());
    }

    #[test]
    fn skips_blank_frames_and_spaced_marks() {
        // Разделитель может быть с отступами, а пустой кадр между ними не должен
        // попадать в анимацию: иначе обложка мигала бы пустотой.
        let art = AsciiArt::parse("##\n##\n  @FRAME@  \n\n   \n@FRAME@\n@@\n@@\n")
            .expect("арт разбирается");
        assert_eq!(art.frame_count(), 2);
        assert_eq!(art.stretched_frame(1, 2, 2)[0], "@@");
    }

    #[test]
    fn stretches_to_fill_area() {
        let art = AsciiArt::parse("ab\ncd").expect("арт разбирается");
        let stretched = art.stretched(4, 4);
        assert_eq!(stretched, vec!["aabb", "aabb", "ccdd", "ccdd"]);

        let squeezed = art.stretched(1, 1);
        assert_eq!(squeezed.len(), 1);
        assert_eq!(text_width(&squeezed[0]), 1);
    }

    #[test]
    fn luminance_and_shade_follow_the_ramp() {
        assert_eq!(art_luminance('█'), 1.0);
        assert_eq!(art_luminance(' '), 0.0);
        assert!(art_luminance('#') > art_luminance('.'));
        assert_eq!(art_shade(' '), -1);
        assert_eq!(art_shade('.'), 0);
        assert_eq!(art_shade('+'), 1);
        assert_eq!(art_shade('#'), 2);
    }

    #[test]
    fn wide_characters_take_one_art_cell() {
        // Клетка арта — это знак, а не терминальная ячейка: иначе ширина соврала бы.
        let art = AsciiArt::parse("日\n本").expect("арт разбирается");
        assert_eq!(art.width(), 1);
        assert_eq!(art.stretched(1, 1), vec!["日"]);
    }
}
