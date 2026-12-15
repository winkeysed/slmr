//! Двойной буфер кадра. Порт `src/ui/canvas.*`.
//!
//! Кадр собирается в памяти и уходит одним куском по изменившемуся
//! прямоугольнику: статические области не перерисовываются, мерцания нет.
//!
//! Клетка помнит не атрибут, а роль цвета (`codeRM.md` §14): тему можно менять
//! на ходу, и уже нарисованное перекрашивается без пересборки кадра. Атрибут
//! и RGB-тройка подставляются при выводе.
//!
//! Буфер не знает про Win32: вывод идёт через [`Surface`], поэтому снимки
//! кадров проверяются без консоли и на любой ОС.
//!
//! Отличия от C++ (исправленные краевые случаи):
//! - широкий знак хранится как ведущая клетка + «хвост», а не как пара UTF-16;
//!   запись поверх половины широкого знака стирает вторую половину;
//! - `row_text` не вставляет пробел после широкого знака из BMP;
//! - смена размера с тем же числом клеток (80×30 → 60×40) тоже даёт полный кадр;
//! - RGB-путь переключает цвет по RGB-тройке, а не по индексу VGA: две роли с
//!   одним ближайшим индексом больше не сливаются в один цвет;
//! - после `present` задний буфер остаётся текущим кадром (копирование вместо
//!   swap), поэтому `row_text`/`role_at`/`attribute_at` читаются и до, и после вывода.

use std::fmt::Write as _;
use std::io;

use slmm_core::{
    COLOR_ROLE_COUNT, ColorRole, Palette, Rect, RoleColor, diff_rect_by, make_palette, rune_width,
};

/// Вторая клетка широкого знака. `U+0000` из текста сюда не попадает: у него
/// нулевая ширина, и `put` его пропускает.
const TAIL: char = '\0';

/// Роль клетки, которую ещё не выводили: заведомо не совпадает ни с одной
/// живой, поэтому первый кадр отличается от пустого буфера и уходит целиком.
const SENTINEL_ROLE: u8 = u8::MAX;

/// Атрибут консоли для неизвестной роли: серый на чёрном.
const DEFAULT_ATTRIBUTE: u16 = 0x07;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    ch: char,
    role: u8,
}

impl Cell {
    const BLANK: Self = Self {
        ch: ' ',
        role: ColorRole::Normal as u8,
    };
    const UNDRAWN: Self = Self {
        ch: ' ',
        role: SENTINEL_ROLE,
    };
}

/// Клетка для `WriteConsoleOutputW`: одна единица UTF-16 и атрибут (младшие 4 бита
/// — знак, старшие — фон). То же, что `CHAR_INFO`, но без union и без Win32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleCell {
    pub ch: u16,
    pub attributes: u16,
}

/// Куда уходит готовый кадр. Терминал — настоящая реализация, в тестах — запись
/// в память.
pub trait Surface {
    /// Умеет писать клетки напрямую (`WriteConsoleOutputW`). Иначе 16-цветный
    /// кадр тоже уходит управляющими последовательностями.
    fn has_cells(&self) -> bool;

    /// Клетки прямоугольника `dirty` (координаты от 0, включительно), строка
    /// за строкой: `cells.len() == dirty.width() * dirty.height()`.
    fn write_cells(&mut self, cells: &[ConsoleCell], dirty: Rect) -> io::Result<()>;

    /// Готовый поток VT: позиция, цвет, знаки. Уходит одной записью.
    fn write_vt(&mut self, bytes: &[u8]) -> io::Result<()>;
}

#[derive(Debug)]
pub struct Canvas {
    width: usize,
    height: usize,
    full: bool,
    vt: bool,
    palette: Palette,
    /// То, что сейчас на экране.
    front: Vec<Cell>,
    /// Кадр, который сейчас собирается.
    back: Vec<Cell>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            full: true,
            vt: false,
            palette: make_palette(0),
            front: Vec::new(),
            back: Vec::new(),
        }
    }

    /// Начало кадра: задний буфер очищается. Новый размер сбрасывает оба
    /// буфера, и кадр уходит целиком.
    pub fn begin(&mut self, width: usize, height: usize) {
        let count = width.saturating_mul(height);
        if width != self.width || height != self.height || self.back.len() != count {
            self.width = width;
            self.height = height;
            self.front = vec![Cell::UNDRAWN; count];
            self.back = vec![Cell::BLANK; count];
            self.full = true;
        } else {
            self.back.fill(Cell::BLANK);
        }
    }

    /// Следующий `present` отправит кадр целиком.
    pub fn invalidate(&mut self) {
        self.full = true;
    }

    /// Тема. Смена палитры перекрашивает уже нарисованное: следующий кадр
    /// уходит целиком, но без пересборки содержимого.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.full = true;
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Терминал умеет VT: только тогда возможен RGB-вывод, и только для RGB-темы.
    pub fn set_vt(&mut self, supported: bool) {
        if self.vt != supported {
            self.vt = supported;
            self.full = true;
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Текст с клетки (`row`, `column`), координаты от 1. Что не влезло в
    /// строку, отрезается по целому знаку. Комбинирующие и управляющие знаки
    /// клетку не занимают и пропускаются.
    pub fn put(&mut self, row: i32, column: i32, text: &str, role: ColorRole) {
        let (Ok(row), Ok(column)) = (usize::try_from(row), usize::try_from(column)) else {
            return;
        };
        if !(1..=self.height).contains(&row) || !(1..=self.width).contains(&column) {
            return;
        }
        let role = role.index() as u8;
        let start = (row - 1) * self.width;
        let mut x = column - 1;
        for ch in text.chars() {
            let Ok(cells) = usize::try_from(rune_width(ch)) else {
                continue;
            };
            if cells == 0 {
                continue;
            }
            if x + cells > self.width {
                break;
            }
            self.place(start, start + x, ch, cells, role);
            x += cells;
        }
    }

    fn place(&mut self, row_start: usize, offset: usize, ch: char, cells: usize, role: u8) {
        // Пишем в хвост широкого знака: его левая половина осиротеет.
        if self.back[offset].ch == TAIL && offset > row_start {
            self.back[offset - 1].ch = ' ';
        }
        self.back[offset] = Cell { ch, role };
        if cells == 2 {
            self.back[offset + 1] = Cell { ch: TAIL, role };
        }
        // Переписали левую половину широкого знака: его хвост становится пробелом.
        let after = offset + cells;
        if after < row_start + self.width && self.back[after].ch == TAIL {
            self.back[after].ch = ' ';
        }
    }

    /// Отправить кадр. Уходит только изменившийся прямоугольник (или весь кадр
    /// после смены размера, темы или `invalidate`). При ошибке записи состояние не
    /// меняется: следующий `present` повторит тот же вывод.
    ///
    /// Нельзя чистить экран ANSI-последовательностью перед этим вызовом: вернётся
    /// мерцание (`codeRM.md` §14).
    pub fn present<S: Surface + ?Sized>(&mut self, surface: &mut S) -> io::Result<()> {
        let Some(dirty) = self.dirty_rect() else {
            return Ok(());
        };
        if self.vt && self.palette.rgb {
            surface.write_vt(self.vt_rgb(dirty).as_bytes())?;
        } else if surface.has_cells() {
            surface.write_cells(&self.console_cells(dirty), dirty)?;
        } else {
            surface.write_vt(self.vt_indexed(dirty).as_bytes())?;
        }
        self.front.copy_from_slice(&self.back);
        self.full = false;
        Ok(())
    }

    /// Прямоугольник вывода, расширенный до целых широких знаков. `None` — кадр
    /// не изменился.
    fn dirty_rect(&self) -> Option<Rect> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let mut dirty = if self.full {
            Rect {
                x0: 0,
                y0: 0,
                x1: self.width as i32 - 1,
                y1: self.height as i32 - 1,
            }
        } else {
            diff_rect_by(&self.front, &self.back, self.width, self.height, |a, b| {
                a == b
            })
        };
        if dirty.is_empty() {
            return None;
        }
        // Край прямоугольника не должен резать широкий знак пополам: иначе вывод
        // начнётся с осиротевшего хвоста или потеряет правую половину.
        let rows = dirty.y0 as usize..=dirty.y1 as usize;
        let x0 = dirty.x0 as usize;
        let x1 = dirty.x1 as usize;
        if x0 > 0
            && rows
                .clone()
                .any(|row| self.back[row * self.width + x0].ch == TAIL)
        {
            dirty.x0 -= 1;
        }
        if x1 + 1 < self.width
            && rows
                .clone()
                .any(|row| self.back[row * self.width + x1 + 1].ch == TAIL)
        {
            dirty.x1 += 1;
        }
        Some(dirty)
    }

    /// Обычный путь: атрибуты по палитре, один `WriteConsoleOutputW` на прямоугольник.
    fn console_cells(&self, dirty: Rect) -> Vec<ConsoleCell> {
        let mut out = Vec::with_capacity((dirty.width() * dirty.height()) as usize);
        for row in dirty.y0 as usize..=dirty.y1 as usize {
            for column in dirty.x0 as usize..=dirty.x1 as usize {
                let index = row * self.width + column;
                let cell = self.back[index];
                let mut units = [0u16; 2];
                let ch = if cell.ch == TAIL {
                    // Хвост: нижняя половина суррогатной пары для знака вне BMP,
                    // иначе пробел — как в C++.
                    let lead = index.checked_sub(1).map_or(' ', |i| self.back[i].ch);
                    let encoded = lead.encode_utf16(&mut units);
                    if encoded.len() == 2 {
                        encoded[1]
                    } else {
                        u16::from(b' ')
                    }
                } else {
                    let encoded = cell.ch.encode_utf16(&mut units);
                    // Знак вне BMP шириной в одну клетку: суррогатная пара не помещается.
                    let has_tail = column + 1 < self.width && self.back[index + 1].ch == TAIL;
                    if encoded.len() == 1 || has_tail {
                        encoded[0]
                    } else {
                        0xFFFD
                    }
                };
                out.push(ConsoleCell {
                    ch,
                    attributes: self.attribute(cell.role),
                });
            }
        }
        out
    }

    /// RGB-путь: тот же прямоугольник, но цвет каждой клетки — тройкой байт.
    /// Сначала позиция, затем знаки с переключением цвета только при смене.
    fn vt_rgb(&self, dirty: Rect) -> String {
        self.vt_stream(dirty, |out, color| {
            let [fr, fg, fb] = color.fg_rgb;
            let [br, bg, bb] = color.bg_rgb;
            let _ = write!(out, "\x1b[38;2;{fr};{fg};{fb}m\x1b[48;2;{br};{bg};{bb}m");
        })
    }

    /// 16 цветов без `WriteConsoleOutputW` (терминалы вне Windows): те же индексы
    /// палитры, что и в атрибуте консоли.
    fn vt_indexed(&self, dirty: Rect) -> String {
        self.vt_stream(dirty, |out, color| {
            let attribute = attribute_of(color);
            let fg = ansi_color(attribute & 0x0F, 30);
            let bg = ansi_color((attribute >> 4) & 0x0F, 40);
            let _ = write!(out, "\x1b[{fg};{bg}m");
        })
    }

    fn vt_stream(&self, dirty: Rect, mut set_color: impl FnMut(&mut String, &RoleColor)) -> String {
        let mut out = String::with_capacity((dirty.width() * dirty.height()) as usize * 12 + 64);
        for row in dirty.y0 as usize..=dirty.y1 as usize {
            let _ = write!(out, "\x1b[0m\x1b[{};{}H", row + 1, dirty.x0 + 1);
            let mut current: Option<RoleColor> = None;
            for column in dirty.x0 as usize..=dirty.x1 as usize {
                let cell = self.back[row * self.width + column];
                // Широкий знак сам сдвигает курсор на две клетки.
                if cell.ch == TAIL {
                    continue;
                }
                let color = *self.role_color(cell.role);
                if current != Some(color) {
                    set_color(&mut out, &color);
                    current = Some(color);
                }
                out.push(cell.ch);
            }
        }
        out.push_str("\x1b[0m");
        out
    }

    fn role_color(&self, role: u8) -> &RoleColor {
        self.palette
            .roles
            .get(usize::from(role))
            .unwrap_or(&self.palette.roles[ColorRole::Normal.index()])
    }

    /// Атрибут консоли для роли по текущей палитре.
    fn attribute(&self, role: u8) -> u16 {
        if usize::from(role) >= COLOR_ROLE_COUNT {
            return DEFAULT_ATTRIBUTE;
        }
        attribute_of(self.role_color(role))
    }

    fn cell(&self, row: i32, column: i32) -> Option<Cell> {
        let row = usize::try_from(row).ok()?;
        let column = usize::try_from(column).ok()?;
        if !(1..=self.height).contains(&row) || !(1..=self.width).contains(&column) {
            return None;
        }
        Some(self.back[(row - 1) * self.width + column - 1])
    }

    // --- Чтение кадра: снимки в тестах, консоль не нужна ---------------------

    /// Строка кадра (от 1) без хвостовых пробелов.
    pub fn row_text(&self, row: i32) -> String {
        let mut out = String::new();
        let Ok(row) = usize::try_from(row) else {
            return out;
        };
        if !(1..=self.height).contains(&row) {
            return out;
        }
        let start = (row - 1) * self.width;
        out.extend(
            self.back[start..start + self.width]
                .iter()
                .filter(|cell| cell.ch != TAIL)
                .map(|cell| cell.ch),
        );
        out.truncate(out.trim_end_matches(' ').len());
        out
    }

    /// Роль клетки (от 1). За пределами кадра — `Normal`, как в C++.
    pub fn role_at(&self, row: i32, column: i32) -> ColorRole {
        self.cell(row, column)
            .and_then(|cell| ColorRole::ALL.get(usize::from(cell.role)).copied())
            .unwrap_or_default()
    }

    /// Атрибут клетки по текущей палитре. За пределами кадра — 0.
    pub fn attribute_at(&self, row: i32, column: i32) -> u16 {
        self.cell(row, column)
            .map_or(0, |cell| self.attribute(cell.role))
    }

    /// Снимок текста для `insta`: каждая строка начинается с `|`, поэтому
    /// ведущие пробелы и пустые строки не теряются при сравнении.
    pub fn snapshot_text(&self) -> String {
        (1..=self.height as i32)
            .map(|row| format!("|{}", self.row_text(row)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Снимок ролей: по цифре `ColorRole::index` на клетку (хвост широкого знака
    /// тоже клетка).
    pub fn snapshot_roles(&self) -> String {
        (0..self.height)
            .map(|row| {
                let cells = &self.back[row * self.width..(row + 1) * self.width];
                let digits: String = cells
                    .iter()
                    .map(|cell| char::from_digit(u32::from(cell.role), 10).unwrap_or('?'))
                    .collect();
                format!("|{digits}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Атрибут консоли из цвета роли: фон сдвигается на 4 бита. Индекс вне 0..=15
/// заменяется серым знаком или чёрным фоном.
fn attribute_of(color: &RoleColor) -> u16 {
    let fg = if color.fg <= 15 { color.fg } else { 7 };
    let bg = if color.bg <= 15 { color.bg } else { 0 };
    u16::from(fg) | (u16::from(bg) << 4)
}

/// Код SGR для индекса консоли. У Windows биты идут как синий=1, зелёный=2,
/// красный=4, а у ANSI — красный=1, зелёный=2, синий=4; бит 8 — яркий вариант.
/// `base` — 30 для знака, 40 для фона.
fn ansi_color(index: u16, base: u16) -> u16 {
    let bits = index & 0x07;
    let ansi = ((bits & 0x04) >> 2) | (bits & 0x02) | ((bits & 0x01) << 2);
    if index & 0x08 != 0 {
        base + 60 + ansi
    } else {
        base + ansi
    }
}

#[cfg(test)]
mod tests;
