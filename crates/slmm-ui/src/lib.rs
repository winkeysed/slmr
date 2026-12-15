//! `slmm-ui` — экраны, раскладка и кадры. Интерфейс рисует то, что пришло
//! событиями, и не читает файлы, сеть и настройки сам.
//!
//! Порт `src/ui/*` — `reRust.md` §5.6. Шаг 7: терминал и двойной буфер кадра
//! (вариант A: свой `Canvas`, `WriteConsoleOutputW` на Windows, VT в остальных
//! случаях). Шаг 8: экраны (`screen`): плеер, очередь, справка, add,
//! sources/downloads/services.
//!
//! `unsafe` разрешён только в `platform::win32`: там вызовы Win32 консоли.

#![deny(unsafe_code)]

pub mod canvas;
pub mod screen;
pub mod terminal;

mod platform;

pub use canvas::{Canvas, ConsoleCell, Surface};
pub use terminal::{Terminal, install_panic_hook, restore_terminal};
