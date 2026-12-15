//! Ручная проверка шага 7 на настоящей консоли: темы, роли, широкие знаки, частичная
//! перерисовка и восстановление терминала.
//!
//! ```sh
//! cargo run -p slmm-ui --example canvas_demo            # 6 секунд, тема меняется раз в секунду
//! cargo run -p slmm-ui --example canvas_demo -- --panic # в конце паника
//! ```
//!
//! После выхода (и после `--panic` тоже) курсор виден, ввод с эхом, старый текст
//! консоли на месте, а сообщение паники видно в обычном экране.

use std::time::Duration;
use std::{env, io, thread};

use slmm_core::{ColorRole, THEME_COUNT, make_palette, theme_title};
use slmm_ui::{Canvas, Terminal, install_panic_hook};

fn main() -> io::Result<()> {
    install_panic_hook();
    let panic_at_end = env::args().any(|arg| arg == "--panic");

    let mut terminal = Terminal::new()?;
    let mut canvas = Canvas::new();
    canvas.set_vt(terminal.vt());

    for tick in 0..60u32 {
        let theme = (tick / 10) as usize % THEME_COUNT;
        if tick % 10 == 0 {
            canvas.set_palette(make_palette(theme));
        }
        let (width, height) = terminal.size();
        canvas.begin(width, height);
        let title = format!(
            "slmm-ui · тема «{}» · VT: {}",
            theme_title(theme),
            terminal.vt()
        );
        canvas.put(1, 2, &title, ColorRole::Bright);
        for (row, role) in (3..).zip(ColorRole::ALL) {
            canvas.put(
                row,
                2,
                &format!("{:<13}日本語 ♪ 😀 █▓▒░", role.name()),
                role,
            );
        }
        // Меняется только эта строка: остальное не должно мерцать.
        let clock = format!("кадр {tick:>2} · {} мс", terminal.uptime().as_millis());
        canvas.put(13, 2, &clock, ColorRole::Dim);
        canvas.present(&mut terminal)?;
        thread::sleep(Duration::from_millis(100));
    }

    if panic_at_end {
        panic!("проверка: терминал восстановлен до этого сообщения");
    }
    Ok(())
}
