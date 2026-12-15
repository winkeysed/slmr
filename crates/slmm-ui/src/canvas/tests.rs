//! Снимки кадра и вывод без консоли. Инлайн-снимки `insta`: после осознанного
//! изменения рисования — `cargo insta review`.

use super::*;
use slmm_core::ColorRole::{Accent, Alert, Bright, Dim, Normal};

/// Записывает вывод вместо консоли.
#[derive(Default)]
struct Recorder {
    cells: bool,
    fail: bool,
    cell_writes: Vec<(Vec<ConsoleCell>, Rect)>,
    vt_writes: Vec<String>,
}

impl Recorder {
    fn cells() -> Self {
        Self {
            cells: true,
            ..Self::default()
        }
    }

    fn vt() -> Self {
        Self::default()
    }

    fn writes(&self) -> usize {
        self.cell_writes.len() + self.vt_writes.len()
    }

    fn last_rect(&self) -> Rect {
        self.cell_writes.last().expect("был вывод клеток").1
    }

    fn last_text(&self) -> String {
        let cells = &self.cell_writes.last().expect("был вывод клеток").0;
        String::from_utf16_lossy(&cells.iter().map(|c| c.ch).collect::<Vec<_>>())
    }
}

impl Surface for Recorder {
    fn has_cells(&self) -> bool {
        self.cells
    }

    fn write_cells(&mut self, cells: &[ConsoleCell], dirty: Rect) -> io::Result<()> {
        if self.fail {
            return Err(io::Error::other("консоль недоступна"));
        }
        assert_eq!(cells.len(), (dirty.width() * dirty.height()) as usize);
        self.cell_writes.push((cells.to_vec(), dirty));
        Ok(())
    }

    fn write_vt(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.fail {
            return Err(io::Error::other("консоль недоступна"));
        }
        self.vt_writes
            .push(String::from_utf8(bytes.to_vec()).expect("VT — это UTF-8"));
        Ok(())
    }
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// Палитра с одинаковыми цветами у всех ролей: тест меняет нужные сам.
fn flat_palette(rgb: bool) -> Palette {
    Palette {
        roles: [RoleColor {
            fg: 7,
            bg: 0,
            fg_rgb: [1, 2, 3],
            bg_rgb: [0, 0, 0],
        }; COLOR_ROLE_COUNT],
        rgb,
    }
}

// --- put: координаты, обрезка, ширина знаков --------------------------------------

#[test]
fn put_uses_one_based_coordinates_and_clips() {
    let mut canvas = Canvas::new();
    canvas.begin(6, 3);
    canvas.put(1, 1, "abc", Normal);
    canvas.put(2, 4, "xyz!", Accent); // «!» не влезает
    canvas.put(3, 0, "no", Alert); // столбец 0 — мимо
    canvas.put(0, 1, "no", Alert); // строка 0 — мимо
    canvas.put(4, 1, "no", Alert); // ниже кадра
    canvas.put(3, 7, "no", Alert); // правее кадра
    canvas.put(-1, -1, "no", Alert);

    insta::assert_snapshot!(canvas.snapshot_text(), @r"
    |abc
    |   xyz
    |
    ");
    insta::assert_snapshot!(canvas.snapshot_roles(), @r"
    |000000
    |000444
    |000000
    ");
    assert_eq!(canvas.role_at(2, 4), Accent);
    assert_eq!(canvas.role_at(9, 9), Normal);
    assert_eq!(canvas.attribute_at(9, 9), 0);
}

#[test]
fn wide_combining_and_control_characters() {
    let mut canvas = Canvas::new();
    canvas.begin(6, 2);
    canvas.put(1, 1, "日本", Bright);
    // Комбинирующий акцент и табуляция клеток не занимают.
    canvas.put(2, 1, "e\u{301}\tz", Normal);
    // Широкий знак в последнем столбце не влезает и отбрасывается целиком.
    canvas.put(2, 6, "日", Alert);

    insta::assert_snapshot!(canvas.snapshot_text(), @r"
    |日本
    |ez
    ");
    insta::assert_snapshot!(canvas.snapshot_roles(), @r"
    |222200
    |000000
    ");
}

#[test]
fn writing_into_half_of_a_wide_character_erases_the_other_half() {
    let mut canvas = Canvas::new();
    canvas.begin(6, 2);
    canvas.put(1, 1, "日本", Bright);
    canvas.put(1, 2, "a", Dim); // в хвост «日»
    canvas.put(2, 1, "日本", Bright);
    canvas.put(2, 3, "b", Dim); // в голову «本»

    insta::assert_snapshot!(canvas.snapshot_text(), @r"
    | a本
    |日b
    ");
    insta::assert_snapshot!(canvas.snapshot_roles(), @r"
    |212200
    |221200
    ");
}

// --- present: частичная перерисовка -------------------------------------------------

#[test]
fn first_frame_is_full_then_only_the_changed_box() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();

    canvas.begin(4, 2);
    canvas.put(1, 1, "ab", Normal);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 1);
    assert_eq!(out.last_rect(), rect(0, 0, 3, 1));
    assert_eq!(out.last_text(), "ab      ");

    // Тот же кадр — вывода нет.
    canvas.begin(4, 2);
    canvas.put(1, 1, "ab", Normal);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 1);

    // Одна новая клетка — одна клетка вывода (координаты прямоугольника от 0).
    canvas.begin(4, 2);
    canvas.put(1, 1, "ab", Normal);
    canvas.put(2, 3, "Q", Normal);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 2);
    assert_eq!(out.last_rect(), rect(2, 1, 2, 1));
    assert_eq!(out.last_text(), "Q");

    // Смена только роли — тоже изменение.
    canvas.begin(4, 2);
    canvas.put(1, 1, "ab", Normal);
    canvas.put(2, 3, "Q", Accent);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 3);
    assert_eq!(out.last_rect(), rect(2, 1, 2, 1));
}

#[test]
fn the_frame_stays_readable_after_present() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    canvas.begin(4, 1);
    canvas.put(1, 1, "hi", Accent);
    canvas.present(&mut out).unwrap();
    assert_eq!(canvas.row_text(1), "hi");
    assert_eq!(canvas.role_at(1, 2), Accent);
}

#[test]
fn failed_write_is_retried_on_the_next_present() {
    let mut canvas = Canvas::new();
    let mut out = Recorder {
        fail: true,
        ..Recorder::cells()
    };
    canvas.begin(3, 1);
    canvas.put(1, 1, "x", Normal);
    assert!(canvas.present(&mut out).is_err());

    out.fail = false;
    canvas.present(&mut out).unwrap();
    assert_eq!(out.last_rect(), rect(0, 0, 2, 0));
}

#[test]
fn palette_change_redraws_everything_without_rebuilding() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    canvas.begin(3, 2);
    canvas.put(2, 2, "z", Alert);
    canvas.present(&mut out).unwrap();

    let mut palette = flat_palette(false);
    palette.roles[Alert.index()].fg = 12;
    palette.roles[Alert.index()].bg = 1;
    canvas.set_palette(palette);
    // Ни begin, ни put: клетки помнят роль, атрибут считается заново.
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 2);
    assert_eq!(out.last_rect(), rect(0, 0, 2, 1));
    let cells = &out.cell_writes[1].0;
    assert_eq!(
        cells[4],
        ConsoleCell {
            ch: u16::from(b'z'),
            attributes: 0x1C
        }
    );
    assert_eq!(cells[0].attributes, 0x07);
    assert_eq!(canvas.attribute_at(2, 2), 0x1C);
}

#[test]
fn resize_with_the_same_cell_count_redraws_everything() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    canvas.begin(4, 2);
    canvas.present(&mut out).unwrap();
    canvas.begin(2, 4);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 2);
    assert_eq!(out.last_rect(), rect(0, 0, 1, 3));
}

#[test]
fn dirty_box_never_cuts_a_wide_character() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    let frame = |canvas: &mut Canvas, top: &str, bottom: &str| {
        canvas.begin(4, 3);
        canvas.put(1, 1, top, Normal);
        canvas.put(2, 1, "日", Normal);
        canvas.put(3, 1, bottom, Normal);
    };
    frame(&mut canvas, "abc", "xyz");
    canvas.present(&mut out).unwrap();

    // Меняется столбец 1 в строках 0 и 2; в строке 1 там хвост «日», поэтому
    // прямоугольник расширяется влево до его начала.
    frame(&mut canvas, "aBc", "xYz");
    canvas.present(&mut out).unwrap();
    assert_eq!(out.last_rect(), rect(0, 0, 1, 2));
    assert_eq!(out.last_text(), "aB日 xY");
}

#[test]
fn astral_wide_character_becomes_a_surrogate_pair() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    canvas.begin(2, 1);
    canvas.put(1, 1, "😀", Normal);
    canvas.present(&mut out).unwrap();
    let units: Vec<u16> = out.cell_writes[0].0.iter().map(|c| c.ch).collect();
    assert_eq!(units, [0xD83D, 0xDE00]);
    assert_eq!(canvas.row_text(1), "😀");
}

// --- вывод управляющими последовательностями ----------------------------------------

const RGB_A: &str = "\x1b[38;2;1;2;3m\x1b[48;2;0;0;0m";
const RGB_B: &str = "\x1b[38;2;9;9;9m\x1b[48;2;0;0;0m";

#[test]
fn rgb_theme_switches_color_by_rgb_not_by_vga_index() {
    let mut canvas = Canvas::new();
    // У Accent другая RGB-тройка, но тот же ближайший индекс VGA (7).
    let mut palette = flat_palette(true);
    palette.roles[Accent.index()].fg_rgb = [9, 9, 9];
    canvas.set_palette(palette);
    canvas.set_vt(true);
    // RGB идёт через VT даже там, где есть запись клеток.
    let mut out = Recorder::cells();
    canvas.begin(3, 1);
    canvas.put(1, 1, "a", Normal);
    canvas.put(1, 2, "b", Accent);
    canvas.present(&mut out).unwrap();

    assert!(out.cell_writes.is_empty());
    let expected = format!("\x1b[0m\x1b[1;1H{RGB_A}a{RGB_B}b{RGB_A} \x1b[0m");
    assert_eq!(out.vt_writes, [expected]);
}

#[test]
fn vt_positions_each_row_and_skips_wide_tails() {
    let mut canvas = Canvas::new();
    canvas.set_palette(flat_palette(true));
    canvas.set_vt(true);
    let mut out = Recorder::vt();
    canvas.begin(4, 2);
    canvas.put(1, 1, "日a", Normal);
    canvas.present(&mut out).unwrap();

    let expected = format!("\x1b[0m\x1b[1;1H{RGB_A}日a \x1b[0m\x1b[2;1H{RGB_A}    \x1b[0m");
    assert_eq!(out.vt_writes, [expected]);
}

#[test]
fn without_cell_output_16_colors_go_through_sgr() {
    let mut canvas = Canvas::new();
    let mut palette = flat_palette(false);
    palette.roles[Normal.index()].fg = 12; // ярко-красный в нумерации Windows
    palette.roles[Normal.index()].bg = 1; // синий
    canvas.set_palette(palette);
    let mut out = Recorder::vt();
    canvas.begin(1, 1);
    canvas.put(1, 1, "z", Normal);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.vt_writes, ["\x1b[0m\x1b[1;1H\x1b[91;44mz\x1b[0m"]);
}

#[test]
fn windows_color_bits_map_to_ansi() {
    // чёрный, синий, зелёный, голубой, красный, пурпурный, жёлтый, серый
    let normal: Vec<u16> = (0..8).map(|i| ansi_color(i, 30)).collect();
    assert_eq!(normal, [30, 34, 32, 36, 31, 35, 33, 37]);
    let bright: Vec<u16> = (8..16).map(|i| ansi_color(i, 40)).collect();
    assert_eq!(bright, [100, 104, 102, 106, 101, 105, 103, 107]);
}

#[test]
fn attribute_clamps_indices_outside_the_console_palette() {
    let color = RoleColor {
        fg: 200,
        bg: 20,
        ..RoleColor::default()
    };
    assert_eq!(attribute_of(&color), 0x07);
    let color = RoleColor {
        fg: 14,
        bg: 1,
        ..RoleColor::default()
    };
    assert_eq!(attribute_of(&color), 0x1E);
}

#[test]
fn empty_canvas_writes_nothing() {
    let mut canvas = Canvas::new();
    let mut out = Recorder::cells();
    canvas.begin(0, 5);
    canvas.put(1, 1, "x", Normal);
    canvas.present(&mut out).unwrap();
    assert_eq!(out.writes(), 0);
    assert_eq!(canvas.snapshot_text(), "|\n|\n|\n|\n|");
}
