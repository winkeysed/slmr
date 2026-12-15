//! Нажатия и клики за кадр.
//!
//! Чтение консоли отделено от разбора: [`read_input`] забирает события у
//! платформы, а `handle_input` работает с готовым [`InputBatch`]. Так каждую клавишу
//! можно проверить тестом без консоли.

use crate::platform;

/// Код для печатного знака вне ASCII там, где виртуального кода клавиши
/// нет (терминалы вне Windows). С горячими клавишами не совпадает, а в поле
/// ввода попадает сам символ.
pub const KEY_TEXT: i32 = 0x1000;

/// Одно нажатие: код для горячих клавиш (`normalize_key`) и символ раскладки
/// для текстовых полей. Ссылки набираются по позиции клавиши (ASCII), а
/// текстовые поля могут принимать символ раскладки.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    pub code: i32,
    pub character: Option<char>,
}

impl KeyPress {
    /// Нажатие без символа: стрелки, Enter, Esc.
    pub fn key(code: i32) -> Self {
        Self {
            code,
            character: None,
        }
    }

    /// Нажатие ASCII-клавиши: код и символ совпадают.
    pub fn ascii(character: char) -> Self {
        Self {
            code: character as i32,
            character: Some(character),
        }
    }

    /// Клавиша `code` на раскладке, которая дала `character`: русская `N` —
    /// это `KeyPress::typed('n' as i32, 'т')`.
    pub fn typed(code: i32, character: char) -> Self {
        Self {
            code,
            character: Some(character),
        }
    }
}

/// Событие мыши в клетках окна: с единицы, как у `Canvas::put`. `wheel` —
/// `-1`, `0` или `+1`; ноль — нажатие кнопки.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseClick {
    pub row: i32,
    pub column: i32,
    pub wheel: i32,
}

/// Всё, что накопилось с прошлого кадра.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputBatch {
    pub keys: Vec<KeyPress>,
    pub clicks: Vec<MouseClick>,
}

impl InputBatch {
    pub fn keys(keys: impl IntoIterator<Item = KeyPress>) -> Self {
        Self {
            keys: keys.into_iter().collect(),
            clicks: Vec::new(),
        }
    }

    pub fn clicks(clicks: impl IntoIterator<Item = MouseClick>) -> Self {
        Self {
            keys: Vec::new(),
            clicks: clicks.into_iter().collect(),
        }
    }
}

/// Нажатия и клики с прошлого кадра, без ожидания. `None` — консольного
/// ввода нет (перенаправленный `stdin`, запуск без окна): без клавиш
/// плеером нельзя ни пользоваться, ни остановить его.
pub fn read_input() -> Option<InputBatch> {
    let mut batch = InputBatch::default();
    platform::read_input(&mut batch.keys, &mut batch.clicks).then_some(batch)
}

/// Дописать нажатие в поле ввода. `prefer_layout` — брать символ раскладки вне
/// ASCII; иначе буква берётся по позиции клавиши.
pub(crate) fn append_typed(text: &mut String, key: &KeyPress, prefer_layout: bool) {
    if let Some(character) = key.character.filter(|c| prefer_layout && !c.is_ascii()) {
        text.push(character);
        return;
    }
    if (32..127).contains(&key.code) {
        text.push(char::from(key.code as u8));
        return;
    }
    // Нет ASCII-кода клавиши (например, `KEY_TEXT` вне Windows), но есть символ. Для полей
    // только из ASCII символ вне ASCII не берётся.
    if let Some(character) = key
        .character
        .filter(|c| !c.is_control() && (prefer_layout || c.is_ascii()))
    {
        text.push(character);
    }
}

/// Убрать последний символ целиком, а не последний байт.
pub(crate) fn drop_last_rune(text: &mut String) {
    text.pop();
}
