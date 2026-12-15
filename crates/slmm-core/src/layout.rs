//! Геометрия интерфейса: как делить окно на панели, из каких глифов складывается
//! рамка на пересечениях, как выглядят полосы прогресса и громкости, какое окно
//! строк показывать в списке. Всё считается в клетках терминала; ни про Win32,
//! ни про отрисовку здесь не сказано — поэтому это проверяется юнит-тестами.
//!
//! Порт `src/core/layout.h`.

use crate::appearance::{
    BarStyle, LayoutMode, bar_empty_glyph, bar_fill_glyph, bar_volume_fill_glyph,
};
use crate::text::{glyph_run, text_width};

/// Ниже этого размера компоновка с рамками не помещается.
pub const MIN_LAYOUT_WIDTH: i32 = 72;
pub const MIN_LAYOUT_HEIGHT: i32 = 22;

/// Минимальная ширина колонки текста: на уже строки рвутся на каждом втором
/// слове, и текст становится нечитаемым.
pub const LYRICS_MIN_WIDTH: i32 = 30;
/// Левая колонка уже этой ширины не берёт обложку и список: подписи не помещаются.
pub const LEFT_MIN_WIDTH: i32 = 33;

/// Область в клетках: координаты 1-based и включительно, как у записи клетки в
/// канвас.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub top: i32,
    pub bottom: i32,
    pub left: i32,
    pub right: i32,
}

impl Area {
    pub const EMPTY: Self = Self {
        top: 0,
        bottom: -1,
        left: 0,
        right: -1,
    };

    pub const fn width(&self) -> i32 {
        self.right - self.left + 1
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top + 1
    }

    pub const fn is_empty(&self) -> bool {
        self.bottom < self.top || self.right < self.left
    }
}

impl Default for Area {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Попадание клетки в область: по этому мышь узнаёт, в какую панель кликнули.
pub fn inside(area: &Area, row: i32, column: i32) -> bool {
    !area.is_empty()
        && row >= area.top
        && row <= area.bottom
        && column >= area.left
        && column <= area.right
}

// ---------------------------------------------------------------------------
// Линии рамки
// ---------------------------------------------------------------------------

/// Клетки, занятые линиями рамки. Пересечение двух линий — это одна клетка, а не
/// две, поэтому панель, примыкающая к разделителю, не даёт двойную черту. По
/// наличию соседей клетка получает уголок, крест или T-образный стык.
#[derive(Clone, Debug, Default)]
pub struct LineGrid {
    width: usize,
    height: usize,
    marks: Vec<u8>,
}

impl LineGrid {
    const HORIZONTAL: u8 = 1;
    const VERTICAL: u8 = 2;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        self.width = width.max(0) as usize;
        self.height = height.max(0) as usize;
        self.marks.clear();
        self.marks.resize(self.width * self.height, 0);
    }

    pub fn clear(&mut self) {
        self.marks.fill(0);
    }

    pub fn horizontal(&mut self, row: i32, from_column: i32, to_column: i32) {
        for column in from_column..=to_column {
            self.mark(row, column, Self::HORIZONTAL);
        }
    }

    pub fn vertical(&mut self, column: i32, from_row: i32, to_row: i32) {
        for row in from_row..=to_row {
            self.mark(row, column, Self::VERTICAL);
        }
    }

    /// Прямоугольник целиком: четыре стороны, углы помечены обеими осями, поэтому
    /// стык с другой линией получится правильным.
    pub fn draw_box(&mut self, outer: &Area) {
        if outer.is_empty() {
            return;
        }
        self.horizontal(outer.top, outer.left, outer.right);
        self.horizontal(outer.bottom, outer.left, outer.right);
        self.vertical(outer.left, outer.top, outer.bottom);
        self.vertical(outer.right, outer.top, outer.bottom);
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Глиф клетки рамки; `None` — линии в ней нет.
    pub fn glyph_at(&self, row: i32, column: i32) -> Option<char> {
        let self_axis = self.cell(row, column);
        if self_axis == 0 {
            return None;
        }
        // Сосед считается только по своей оси: горизонтальная линия над клеткой
        // вертикали не соединяет.
        let up = self.cell(row.saturating_sub(1), column) & Self::VERTICAL != 0;
        let down = self.cell(row.saturating_add(1), column) & Self::VERTICAL != 0;
        let left = self.cell(row, column.saturating_sub(1)) & Self::HORIZONTAL != 0;
        let right = self.cell(row, column.saturating_add(1)) & Self::HORIZONTAL != 0;
        let lines = u8::from(up) + u8::from(down) + u8::from(left) + u8::from(right);

        let glyph = match lines {
            4 => '┼',
            3 if up && left && right => '┴',
            3 if down && left && right => '┬',
            3 if up && down && right => '├',
            3 => '┤', // up && down && left
            2 if up && down => '│',
            2 if left && right => '─',
            2 if down && right => '┌',
            2 if down && left => '┐',
            2 if up && right => '└',
            2 => '┘', // up && left
            1 if up || down => '│',
            1 => '─',
            _ => {
                if self_axis & Self::VERTICAL != 0 {
                    '│'
                } else {
                    '─'
                }
            }
        };
        Some(glyph)
    }

    fn mark(&mut self, row: i32, column: i32, axis: u8) {
        if let Some(index) = self.offset(row, column) {
            self.marks[index] |= axis;
        }
    }

    fn cell(&self, row: i32, column: i32) -> u8 {
        self.offset(row, column)
            .map_or(0, |index| self.marks[index])
    }

    fn offset(&self, row: i32, column: i32) -> Option<usize> {
        if row < 1 || row as usize > self.height || column < 1 || column as usize > self.width {
            return None;
        }
        Some((row as usize - 1) * self.width + (column as usize - 1))
    }
}

// ---------------------------------------------------------------------------
// Компоновка окна
// ---------------------------------------------------------------------------

/// Что нужно знать о содержимом, чтобы разложить окно: режимы показа, режим
/// компоновки и длина списка. Панели прячутся сами, если для них не осталось места.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutInput {
    pub width: i32,
    pub height: i32,
    pub show_art: bool,
    pub show_lyrics: bool,
    pub track_count: i32,
    pub mode: LayoutMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Внешняя рамка: от первой строки до предпоследней.
    pub frame: Area,
    /// Колонки между верхней рамкой и транспортом.
    pub body: Area,
    /// Обложка и список.
    pub left: Area,
    /// Текст; при одной колонке совпадает с `body`.
    pub right: Area,
    pub art: Area,
    pub playlist: Area,
    /// Название трека и полосы.
    pub transport: Area,
    /// Строка названия; в компактном режиме её нет.
    pub title_line: Area,
    /// Подсказки клавиш.
    pub footer: Area,
    /// Колонка вертикальной линии, 0 — колонок нет.
    pub split: i32,
    /// Линия над транспортной частью.
    pub divider_row: i32,
    /// Линия над подсказками.
    pub footer_row: i32,
    /// Линия между обложкой и списком.
    pub playlist_row: i32,
    /// Строка сообщений под рамкой.
    pub status_row: i32,
    pub show_playlist: bool,
}

/// Окно списка: первое видимое положение и число строк. Курсор удерживается в
/// видимой области минимальным сдвигом, поэтому список не запрыгивает на каждом
/// шаге стрелками.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListWindow {
    pub first: i32,
    pub rows: i32,
}

pub fn list_window(index: i32, count: i32, rows: i32, previous_first: i32) -> ListWindow {
    let mut window = ListWindow::default();
    if count <= 0 || rows <= 0 {
        return window;
    }
    window.rows = rows.min(count);
    let limit = (count - window.rows).max(0);
    let mut first = previous_first.clamp(0, limit);
    let position = index.clamp(0, count - 1);
    if position < first {
        first = position;
    } else if position >= first + window.rows {
        first = position - window.rows + 1;
    }
    window.first = first.clamp(0, limit);
    window
}

/// Полоса из двух частей: заполнение и остаток. Раздельные строки нужны, чтобы
/// экранировать их разными цветами, а не одним.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bar {
    pub filled: String,
    pub empty: String,
}

impl Bar {
    pub fn cells(&self) -> usize {
        text_width(&self.filled) + text_width(&self.empty)
    }
}

/// Полоса прогресса: сыгранное — плотным знаком набора, остаток — светлым. У
/// наборов с восьмушками граничная клетка добирается долями, чтобы полоса шла
/// непрерывно, а не прыгала раз в несколько секунд: доли есть только у блоков,
/// остальные наборы ставят границу целой клеткой.
pub fn progress_bar(position: i64, duration: i64, cells: usize, style: BarStyle) -> Bar {
    let mut bar = Bar::default();
    if cells == 0 {
        return bar;
    }
    let fill = bar_fill_glyph(style);
    let rest = bar_empty_glyph(style).to_string();
    if duration <= 0 {
        bar.empty = glyph_run(&rest, cells);
        return bar;
    }

    const EIGHTHS: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
    let parts = cells as i64 * 8;
    let played = position.clamp(0, duration) * parts / duration;
    let full = ((played / 8) as usize).min(cells);
    let fraction = (played % 8) as usize;

    bar.filled = glyph_run(&fill.to_string(), full);
    if fraction > 0 && full < cells {
        bar.filled.push(if style == BarStyle::Blocks {
            EIGHTHS[fraction]
        } else {
            fill
        });
    }
    bar.empty = glyph_run(&rest, cells - text_width(&bar.filled));
    bar
}

/// Полоса громкости: заполнение мягким знаком набора, остаток светлым.
pub fn volume_bar(volume: i32, cells: usize, style: BarStyle) -> Bar {
    let mut bar = Bar::default();
    if cells == 0 {
        return bar;
    }
    let filled = (i64::from(volume) * cells as i64 / 1000).clamp(0, cells as i64) as usize;
    bar.filled = glyph_run(&bar_volume_fill_glyph(style).to_string(), filled);
    bar.empty = glyph_run(&bar_empty_glyph(style).to_string(), cells - filled);
    bar
}

pub fn make_layout(input: &LayoutInput) -> Layout {
    let mut layout = Layout::default();
    let width = input.width;
    let height = input.height;
    if width < MIN_LAYOUT_WIDTH || height < MIN_LAYOUT_HEIGHT {
        return layout;
    }

    let compact = input.mode == LayoutMode::Compact;
    // Строки сверху вниз: рамка, колонки, разделитель, транспорт, разделитель,
    // подсказки, нижняя рамка и под ней — строка сообщений. В компактном режиме
    // строка названия уходит в рамку, поэтому транспорту хватает одной строки, а
    // телу достаётся ещё одна.
    layout.frame = Area {
        top: 1,
        bottom: height - 1,
        left: 1,
        right: width,
    };
    layout.status_row = height;
    layout.footer = Area {
        top: height - 2,
        bottom: height - 2,
        left: 2,
        right: width - 1,
    };
    layout.footer_row = height - 3;
    if compact {
        layout.transport = Area {
            top: height - 4,
            bottom: height - 4,
            left: 2,
            right: width - 1,
        };
        layout.divider_row = height - 5;
        layout.body = Area {
            top: 2,
            bottom: height - 6,
            left: 2,
            right: width - 1,
        };
    } else {
        layout.transport = Area {
            top: height - 5,
            bottom: height - 4,
            left: 2,
            right: width - 1,
        };
        layout.title_line = Area {
            top: height - 5,
            bottom: height - 5,
            left: 2,
            right: width - 1,
        };
        layout.divider_row = height - 6;
        layout.body = Area {
            top: 2,
            bottom: height - 7,
            left: 2,
            right: width - 1,
        };
    }

    // Обложка в компактном режиме не рисуется вовсе: место важнее картинки.
    let want_art = input.show_art && !compact;
    // Левая колонка нужна, если есть что в неё положить: обложку или список.
    // Без текста колонки не нужны вовсе — панель растягивается на всё окно.
    let columns = (want_art || input.track_count > 0) && input.show_lyrics;
    layout.left = layout.body;
    layout.right = layout.body;
    if columns {
        // Доля левой колонки зависит от режима: обычный — две пятых, широкий —
        // почти половина, компактный — узкая полоса под один список.
        let widest = LEFT_MIN_WIDTH.max(width - LYRICS_MIN_WIDTH - 3);
        let share = match input.mode {
            LayoutMode::Wide => (width * 48 / 100).clamp(LEFT_MIN_WIDTH, 76.min(widest)),
            LayoutMode::Compact => (width / 3).clamp(26, 44.min(widest)),
            LayoutMode::Normal => (width * 2 / 5).clamp(LEFT_MIN_WIDTH, widest),
        };
        layout.split = share;
        layout.left = Area {
            top: layout.body.top,
            bottom: layout.body.bottom,
            left: 2,
            right: layout.split - 1,
        };
        layout.right = Area {
            top: layout.body.top,
            bottom: layout.body.bottom,
            left: layout.split + 1,
            right: width - 1,
        };
    }

    // Список под обложкой требует места и для неё: шесть строк пластинку ещё
    // показывают, три строки списка — уже читаемый кусок очереди. Без обложки
    // список забирает колонку целиком.
    let rows = layout.left.height();
    let list_rows = (rows / 3).clamp(3, 12);
    layout.show_playlist =
        input.track_count > 0 && layout.left.width() >= 24 && (!want_art || rows >= list_rows + 7);

    if !layout.show_playlist {
        layout.art = if want_art { layout.left } else { Area::EMPTY };
    } else if want_art {
        layout.playlist_row = layout.left.bottom - list_rows;
        layout.playlist = Area {
            top: layout.playlist_row + 1,
            bottom: layout.left.bottom,
            left: layout.left.left,
            right: layout.left.right,
        };
        layout.art = Area {
            top: layout.left.top,
            bottom: layout.playlist_row - 1,
            left: layout.left.left,
            right: layout.left.right,
        };
    } else {
        layout.playlist = layout.left;
    }
    layout
}

/// Линии компоновки. Вертикальная линия колонок доходит до разделителя
/// транспорта, поэтому на стыках получаются «┬» и «┴», а не наложенные друг на
/// друга черты.
pub fn layout_lines(layout: &Layout, grid: &mut LineGrid) {
    if layout.frame.is_empty() {
        return;
    }
    grid.draw_box(&layout.frame);
    grid.horizontal(layout.divider_row, layout.frame.left, layout.frame.right);
    grid.horizontal(layout.footer_row, layout.frame.left, layout.frame.right);
    if layout.split > 0 {
        grid.vertical(layout.split, layout.frame.top, layout.divider_row);
    }
    if layout.playlist_row > 0 {
        grid.horizontal(layout.playlist_row, layout.frame.left, layout.split);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(top: i32, bottom: i32, left: i32, right: i32) -> Area {
        Area {
            top,
            bottom,
            left,
            right,
        }
    }

    #[test]
    fn area_holds_cells_and_guards_edges() {
        let area = area(2, 5, 3, 7);
        assert_eq!(area.width(), 5);
        assert_eq!(area.height(), 4);
        assert!(!area.is_empty());
        assert!(inside(&area, 2, 3)); // левый верхний угол — внутри
        assert!(inside(&area, 5, 7)); // правый нижний — тоже
        assert!(!inside(&area, 1, 3));
        assert!(!inside(&area, 6, 5));
        assert!(!inside(&area, 3, 2));
        assert!(!inside(&area, 3, 8));
        assert!(Area::EMPTY.is_empty());
        assert!(!inside(&Area::EMPTY, 1, 1));
        assert_eq!(Area::EMPTY.width(), 0);
        assert_eq!(Area::EMPTY.height(), 0);
    }

    #[test]
    fn line_grid_draws_corners_and_tees() {
        let mut grid = LineGrid::new();
        grid.resize(5, 5);

        grid.draw_box(&area(1, 3, 1, 5));
        assert_eq!(grid.glyph_at(1, 1), Some('┌'));
        assert_eq!(grid.glyph_at(1, 5), Some('┐'));
        assert_eq!(grid.glyph_at(3, 1), Some('└'));
        assert_eq!(grid.glyph_at(3, 5), Some('┘'));
        assert_eq!(grid.glyph_at(2, 1), Some('│'));
        assert_eq!(grid.glyph_at(1, 2), Some('─'));
        assert_eq!(grid.glyph_at(2, 2), None); // внутри рамки чисто
        assert_eq!(grid.glyph_at(0, 1), None); // вне сетки
        assert_eq!(grid.glyph_at(6, 1), None);

        // Вертикаль к верхней линии — «┬», к нижней — «┴».
        grid.vertical(3, 1, 3);
        assert_eq!(grid.glyph_at(1, 3), Some('┬'));
        assert_eq!(grid.glyph_at(3, 3), Some('┴'));

        // Пересечение двух линий — одна клетка «┼», а не две наложенные черты.
        grid.horizontal(2, 1, 5);
        assert_eq!(grid.glyph_at(2, 3), Some('┼'));
        assert_eq!(grid.glyph_at(2, 1), Some('├'));
        assert_eq!(grid.glyph_at(2, 5), Some('┤'));
    }

    #[test]
    fn line_grid_keeps_single_line_and_resize() {
        let mut grid = LineGrid::new();
        grid.resize(3, 3);
        grid.horizontal(1, 1, 1);
        grid.vertical(3, 1, 1);
        assert_eq!(grid.glyph_at(1, 1), Some('─'));
        assert_eq!(grid.glyph_at(1, 3), Some('│'));

        grid.clear();
        assert_eq!(grid.glyph_at(1, 1), None);
        // Новый размер стирает старые метки, а не растягивает их.
        grid.resize(2, 2);
        assert_eq!(grid.width(), 2);
        assert_eq!(grid.height(), 2);
        assert_eq!(grid.glyph_at(1, 1), None);
    }

    fn normal_input(width: i32, height: i32, track_count: i32) -> LayoutInput {
        LayoutInput {
            width,
            height,
            show_art: true,
            show_lyrics: true,
            track_count,
            mode: LayoutMode::Normal,
        }
    }

    #[test]
    fn fits_minimal_window() {
        let layout = make_layout(&normal_input(72, 22, 10));

        assert_eq!(layout.frame, area(1, 21, 1, 72));
        assert_eq!(layout.status_row, 22);
        assert_eq!(layout.footer_row, 19);
        assert_eq!(layout.footer.top, 20);
        assert_eq!(layout.divider_row, 16);
        assert_eq!(layout.transport.top, 17);
        assert_eq!(layout.transport.bottom, 18);
        assert_eq!(layout.body.top, 2);
        assert_eq!(layout.body.bottom, 15);

        // Колонки делят тело общей линией: левая шире минимальной, правая не уже 30.
        assert_eq!(layout.split, 33);
        assert_eq!(layout.left.left, 2);
        assert_eq!(layout.left.right, 32);
        assert_eq!(layout.right.left, 34);
        assert_eq!(layout.right.right, 71);
        assert!(layout.right.width() >= LYRICS_MIN_WIDTH);

        // Список забирает нижнюю треть колонки, обложке остаётся верх.
        assert!(layout.show_playlist);
        assert_eq!(layout.playlist_row, 11);
        assert_eq!(layout.art.top, 2);
        assert_eq!(layout.art.bottom, 10);
        assert_eq!(layout.playlist.top, 12);
        assert_eq!(layout.playlist.bottom, 15);
        assert_eq!(layout.playlist.left, layout.left.left);
        assert_eq!(layout.playlist.right, layout.left.right);
    }

    #[test]
    fn scales_to_wide_window() {
        let layout = make_layout(&normal_input(140, 40, 50));

        assert_eq!(layout.split, 56);
        assert_eq!(layout.left.width(), 54);
        assert_eq!(layout.right.left, 57);
        assert_eq!(layout.right.width(), 83);
        assert!(layout.show_playlist);
        // Десять строк очереди — это её предел, даже если панель выше.
        assert_eq!(layout.playlist.height(), 10);
        assert_eq!(layout.playlist_row, 23);
        assert_eq!(layout.art.bottom, 22);
        assert_eq!(layout.footer.top, 38);
        assert_eq!(layout.status_row, 40);
    }

    #[test]
    fn hides_panels_without_room() {
        let none = make_layout(&LayoutInput {
            width: 71,
            height: 22,
            ..LayoutInput::default()
        });
        assert!(none.frame.is_empty());
        assert_eq!(none.split, 0);

        let short = make_layout(&LayoutInput {
            width: 72,
            height: 21,
            ..LayoutInput::default()
        });
        assert!(short.frame.is_empty());

        // Без текста колонки не нужны: панель занимает всё тело.
        let single = make_layout(&LayoutInput {
            width: 100,
            height: 30,
            show_art: true,
            show_lyrics: false,
            track_count: 5,
            mode: LayoutMode::Normal,
        });
        assert_eq!(single.split, 0);
        assert_eq!(single.right.left, single.body.left);
        assert_eq!(single.right.right, single.body.right);

        // Узкая левая колонка не тянет список: иначе подписи не помещаются.
        let narrow = make_layout(&LayoutInput {
            width: 72,
            height: 26,
            show_art: false,
            show_lyrics: true,
            track_count: 4,
            mode: LayoutMode::Normal,
        });
        assert_eq!(narrow.split, 33);
        assert_eq!(narrow.left.left, 2);
        assert_eq!(narrow.left.right, 32);
    }

    #[test]
    fn lines_join_panels_without_double_borders() {
        let layout = make_layout(&normal_input(72, 22, 10));
        let mut grid = LineGrid::new();
        grid.resize(72, 22);
        layout_lines(&layout, &mut grid);

        assert_eq!(grid.glyph_at(1, 1), Some('┌'));
        assert_eq!(grid.glyph_at(1, 33), Some('┬')); // разделитель упирается в рамку
        assert_eq!(grid.glyph_at(16, 33), Some('┴')); // кончается на транспорте
        assert_eq!(grid.glyph_at(11, 33), Some('┤')); // линия очереди упирается в разделитель
        assert_eq!(grid.glyph_at(19, 33), Some('─')); // ниже разделителя линии нет
        assert_eq!(grid.glyph_at(16, 1), Some('├')); // рамка и транспорт
        assert_eq!(grid.glyph_at(21, 1), Some('└'));
    }

    #[test]
    fn list_window_keeps_cursor_visible() {
        let top = list_window(0, 10, 3, 0);
        assert_eq!(top.first, 0);
        assert_eq!(top.rows, 3);

        // Курсор ниже окна — сдвиг ровно настолько, чтобы он стал последней строкой.
        assert_eq!(list_window(5, 10, 3, 0).first, 3);
        // Шаг внутри окна ничего не двигает: список не запрыгивает.
        assert_eq!(list_window(4, 10, 3, 3).first, 3);
        // Возврат к началу сдвигает окно обратно.
        assert_eq!(list_window(0, 10, 3, 3).first, 0);
        // Старое смещение за пределом подрезается.
        assert_eq!(list_window(9, 10, 3, 99).first, 7);

        let all = list_window(4, 3, 10, 0);
        assert_eq!(all.rows, 3);
        assert_eq!(all.first, 0);

        let empty = list_window(0, 0, 3, 0);
        assert_eq!(empty.first, 0);
        assert_eq!(empty.rows, 0);
        assert_eq!(list_window(0, 5, 0, 0).rows, 0);
        // Индекс за пределами списка прижимается к последнему треку.
        assert_eq!(list_window(42, 10, 3, 0).first, 7);
    }

    #[test]
    fn progress_bar_keeps_exact_cells() {
        assert_eq!(progress_bar(0, 0, 0, BarStyle::Blocks).cells(), 0);

        let start = progress_bar(0, 100_000, 20, BarStyle::Blocks);
        assert_eq!(start.cells(), 20);
        assert_eq!(start.filled, "");
        assert_eq!(start.empty, glyph_run("░", 20));

        let half = progress_bar(50_000, 100_000, 20, BarStyle::Blocks);
        assert_eq!(half.cells(), 20);
        assert_eq!(half.filled, glyph_run("█", 10));
        assert_eq!(half.empty, glyph_run("░", 10));

        let done = progress_bar(100_000, 100_000, 20, BarStyle::Blocks);
        assert_eq!(done.cells(), 20);
        assert_eq!(done.filled, glyph_run("█", 20));

        // Позиция за концом не вылезает за полосу, отрицательная — не забирает её.
        assert_eq!(
            progress_bar(250_000, 100_000, 12, BarStyle::Blocks).filled,
            glyph_run("█", 12)
        );
        assert_eq!(progress_bar(-500, 100_000, 12, BarStyle::Blocks).filled, "");

        // Граничная клетка добирается восьмушкой.
        let eighth = progress_bar(50_000, 100_000, 3, BarStyle::Blocks);
        assert_eq!(eighth.cells(), 3);
        assert_eq!(eighth.filled, format!("{}▌", glyph_run("█", 1)));
        assert_eq!(eighth.empty, glyph_run("░", 1));

        // Длительность неизвестна — полоса остаётся пустой, но той же длины.
        let unknown = progress_bar(1234, 0, 17, BarStyle::Blocks);
        assert_eq!(unknown.cells(), 17);
        assert_eq!(text_width(&unknown.empty), 17);
    }

    #[test]
    fn volume_bar_keeps_exact_cells() {
        assert_eq!(volume_bar(500, 0, BarStyle::Blocks).cells(), 0);

        let half = volume_bar(500, 10, BarStyle::Blocks);
        assert_eq!(half.cells(), 10);
        assert_eq!(half.filled, glyph_run("▓", 5));
        assert_eq!(half.empty, glyph_run("░", 5));

        assert_eq!(volume_bar(0, 10, BarStyle::Blocks).filled, "");
        assert_eq!(
            volume_bar(1000, 10, BarStyle::Blocks).filled,
            glyph_run("▓", 10)
        );
        assert_eq!(volume_bar(2000, 10, BarStyle::Blocks).cells(), 10);
        assert_eq!(volume_bar(-50, 10, BarStyle::Blocks).filled, "");
        assert_eq!(volume_bar(1000, 7, BarStyle::Blocks).cells(), 7);
    }

    #[test]
    fn layout_modes_rearrange_rows() {
        let mut input = normal_input(100, 30, 5);

        // Компактный режим: без обложки и строки названия, транспорт в одну строку,
        // список забирает всю колонку, тело на строку выше обычного.
        input.mode = LayoutMode::Compact;
        let compact = make_layout(&input);
        assert!(compact.title_line.is_empty());
        assert_eq!(compact.transport.height(), 1);
        assert_eq!(compact.transport.top, 26);
        assert_eq!(compact.divider_row, 25);
        assert_eq!(compact.body.bottom, 24);
        assert!(compact.art.is_empty());
        assert!(compact.show_playlist);
        assert_eq!(compact.playlist.top, compact.body.top);
        assert_eq!(compact.playlist.bottom, compact.body.bottom);

        // Обычный режим: строка названия на месте, обложка и список делят колонку.
        input.mode = LayoutMode::Normal;
        let normal = make_layout(&input);
        assert!(!normal.title_line.is_empty());
        assert_eq!(normal.transport.height(), 2);
        assert_eq!(normal.body.bottom, 23);
        assert!(!normal.art.is_empty());
        assert!(normal.show_playlist);
        assert!(normal.art.height() > 0);

        // Широкий режим отдаёт левой колонке больше, правой — не меньше 30 клеток.
        input.mode = LayoutMode::Wide;
        let wide = make_layout(&input);
        assert!(wide.split > normal.split);
        assert!(wide.right.width() >= LYRICS_MIN_WIDTH);

        // Узкое окно в широком режиме всё равно делит колонки по минимуму.
        input.width = 72;
        let narrow = make_layout(&input);
        assert!(narrow.split >= LEFT_MIN_WIDTH);
        assert!(narrow.right.width() >= LYRICS_MIN_WIDTH);
    }

    #[test]
    fn bar_styles_keep_the_same_cells() {
        let ascii = progress_bar(50_000, 100_000, 4, BarStyle::Ascii);
        assert_eq!(ascii.cells(), 4);
        assert_eq!(ascii.filled, "==");
        assert_eq!(ascii.empty, "--");

        // У наборов без восьмушек граница полосы целая и длина та же.
        assert_eq!(progress_bar(40_000, 100_000, 3, BarStyle::Dots).cells(), 3);
        let unknown = progress_bar(10, 0, 5, BarStyle::Lines);
        assert_eq!(text_width(&unknown.empty), 5);

        // Шкала громкости мягче полосы прогресса: у блоков это ▓, а не █.
        assert_eq!(
            volume_bar(1000, 3, BarStyle::Blocks).filled,
            glyph_run("▓", 3)
        );
        assert_eq!(
            volume_bar(1000, 3, BarStyle::Dots).filled,
            glyph_run("●", 3)
        );
    }
}
