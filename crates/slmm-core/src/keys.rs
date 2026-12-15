//! Нормализация нажатий. Клавиши сравниваются по кодам виртуальных клавиш
//! Win32, а не по символам: символ зависит от раскладки, и на русской раскладке
//! клавиша `N` отдаёт «т», из-за чего горячие клавиши переставали работать.
//!
//! Коды объявлены здесь числами, а не берутся из `windows.h`: ядро обязано
//! собираться без него. Совпадение с Win32 проверяет тест на платформенной
//! стороне.
//!
//! Порт `src/core/keys.h`.

/// Служебные клавиши получают отдельный диапазон, чтобы не столкнуться с
/// буквой или цифрой.
pub const KEY_UP: i32 = 0x100;
pub const KEY_DOWN: i32 = 0x101;
pub const KEY_LEFT: i32 = 0x102;
pub const KEY_RIGHT: i32 = 0x103;
pub const KEY_PAGE_UP: i32 = 0x104;
pub const KEY_PAGE_DOWN: i32 = 0x105;
pub const KEY_HOME: i32 = 0x106;
pub const KEY_END: i32 = 0x107;

pub const VK_BACK: i32 = 0x08;
pub const VK_TAB: i32 = 0x09;
pub const VK_RETURN: i32 = 0x0D;
pub const VK_ESCAPE: i32 = 0x1B;
pub const VK_SPACE: i32 = 0x20;
pub const VK_PAGE_UP: i32 = 0x21;
pub const VK_PAGE_DOWN: i32 = 0x22;
pub const VK_END: i32 = 0x23;
pub const VK_HOME: i32 = 0x24;
pub const VK_LEFT: i32 = 0x25;
pub const VK_UP: i32 = 0x26;
pub const VK_RIGHT: i32 = 0x27;
pub const VK_DOWN: i32 = 0x28;
pub const VK_NUMPAD0: i32 = 0x60;
pub const VK_NUMPAD9: i32 = 0x69;
pub const VK_NUMPAD_MULTIPLY: i32 = 0x6A;
pub const VK_NUMPAD_ADD: i32 = 0x6B;
pub const VK_NUMPAD_SUBTRACT: i32 = 0x6D;
pub const VK_NUMPAD_DECIMAL: i32 = 0x6E;
pub const VK_NUMPAD_DIVIDE: i32 = 0x6F;
pub const VK_OEM_1: i32 = 0xBA;
pub const VK_OEM_PLUS: i32 = 0xBB;
pub const VK_OEM_COMMA: i32 = 0xBC;
pub const VK_OEM_MINUS: i32 = 0xBD;
pub const VK_OEM_PERIOD: i32 = 0xBE;
pub const VK_OEM_2: i32 = 0xBF;
pub const VK_OEM_3: i32 = 0xC0;
pub const VK_OEM_4: i32 = 0xDB;
pub const VK_OEM_5: i32 = 0xDC;
pub const VK_OEM_6: i32 = 0xDD;
pub const VK_OEM_7: i32 = 0xDE;

/// Приводит нажатие к коду, который понимает обработчик клавиш.
///
/// `virtual_key` — код клавиши из события консоли, `shift` — нажат ли Shift,
/// `character` — символ, который дала раскладка (0, если символа нет).
/// Возвращает букву или цифру в нужном регистре, знак препинания, пробел,
/// 27 для Esc, одно из `KEY_*` для служебных клавиш либо 0.
pub fn normalize_key(virtual_key: i32, shift: bool, character: i32) -> i32 {
    // Буквы и цифры основной клавиатуры: их виртуальные коды совпадают с ASCII
    // в верхнем регистре, поэтому сравнение сразу даёт нужную букву.
    if (i32::from(b'A')..=i32::from(b'Z')).contains(&virtual_key) {
        return if shift { virtual_key } else { virtual_key + 32 };
    }
    if (i32::from(b'0')..=i32::from(b'9')).contains(&virtual_key) {
        return virtual_key;
    }
    if (VK_NUMPAD0..=VK_NUMPAD9).contains(&virtual_key) {
        return i32::from(b'0') + (virtual_key - VK_NUMPAD0);
    }

    match virtual_key {
        VK_SPACE => return i32::from(b' '),
        VK_ESCAPE => return 27,
        VK_BACK => return 8,
        VK_RETURN => return 13,
        VK_TAB => return 9,
        VK_UP => return KEY_UP,
        VK_DOWN => return KEY_DOWN,
        VK_LEFT => return KEY_LEFT,
        VK_RIGHT => return KEY_RIGHT,
        VK_PAGE_UP => return KEY_PAGE_UP,
        VK_PAGE_DOWN => return KEY_PAGE_DOWN,
        VK_HOME => return KEY_HOME,
        VK_END => return KEY_END,
        // Знаки: раскладка кладёт на эти клавиши свои символы, а плееру важна
        // именно клавиша, поэтому пара «без Shift / с Shift» задана здесь.
        VK_OEM_4 => return sign(shift, b'[', b'{'),
        VK_OEM_6 => return sign(shift, b']', b'}'),
        VK_OEM_5 => return i32::from(b'\\'),
        VK_OEM_COMMA => return sign(shift, b',', b'<'),
        VK_OEM_PERIOD => return sign(shift, b'.', b'>'),
        VK_OEM_MINUS => return sign(shift, b'-', b'_'),
        VK_OEM_PLUS => return sign(shift, b'=', b'+'),
        VK_OEM_2 => return sign(shift, b'/', b'?'),
        VK_OEM_1 => return sign(shift, b';', b':'),
        VK_OEM_7 => return sign(shift, b'\'', b'"'),
        VK_OEM_3 => return sign(shift, b'`', b'~'),
        VK_NUMPAD_ADD => return i32::from(b'+'),
        VK_NUMPAD_SUBTRACT => return i32::from(b'-'),
        VK_NUMPAD_DECIMAL => return i32::from(b'.'),
        VK_NUMPAD_MULTIPLY => return i32::from(b'*'),
        VK_NUMPAD_DIVIDE => return i32::from(b'/'),
        _ => {}
    }

    // Клавиша вне таблицы: если раскладка дала печатный ASCII-символ, берём его.
    if (32..127).contains(&character) {
        return character;
    }
    0
}

/// Знак клавиши с учётом Shift. Оба символа заданы как байты ASCII.
fn sign(shift: bool, plain: u8, shifted: u8) -> i32 {
    if shift {
        i32::from(shifted)
    } else {
        i32::from(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_codes_follow_the_key_not_the_layout() {
        // Русская раскладка даёт на клавише `N` символ «т»: он не должен влиять.
        assert_eq!(
            normalize_key(i32::from(b'N'), false, 0x0442),
            i32::from(b'n')
        );
        assert_eq!(
            normalize_key(i32::from(b'M'), false, 0x044C),
            i32::from(b'm')
        );
        assert_eq!(
            normalize_key(i32::from(b'E'), true, 0x0423),
            i32::from(b'E')
        );
        assert_eq!(
            normalize_key(i32::from(b'7'), false, i32::from(b'7')),
            i32::from(b'7')
        );

        // Знаки тоже по клавише: `[` — физическая клавиша, а не символ.
        assert_eq!(normalize_key(VK_OEM_4, false, 0x0445), i32::from(b'['));
        assert_eq!(normalize_key(VK_OEM_6, false, 0x044A), i32::from(b']'));
        assert_eq!(normalize_key(VK_OEM_COMMA, true, 0x0411), i32::from(b'<'));
        assert_eq!(normalize_key(VK_OEM_PERIOD, true, 0x042E), i32::from(b'>'));
        assert_eq!(normalize_key(VK_OEM_5, false, 0x0400), i32::from(b'\\'));
        assert_eq!(
            normalize_key(VK_OEM_PLUS, true, i32::from(b'+')),
            i32::from(b'+')
        );
        assert_eq!(normalize_key(VK_OEM_2, true, 0x0427), i32::from(b'?'));
        assert_eq!(
            normalize_key(VK_SPACE, false, i32::from(b' ')),
            i32::from(b' ')
        );
        assert_eq!(normalize_key(VK_ESCAPE, false, 0x001B), 27);
        assert_eq!(normalize_key(VK_BACK, false, 0x0008), 8);

        // Служебные клавиши получают свои коды, а не пару «префикс + код».
        assert_eq!(normalize_key(VK_UP, false, 0), KEY_UP);
        assert_eq!(normalize_key(VK_DOWN, false, 0), KEY_DOWN);
        assert_eq!(normalize_key(VK_LEFT, false, 0), KEY_LEFT);
        assert_eq!(normalize_key(VK_RIGHT, false, 0), KEY_RIGHT);
        assert_eq!(normalize_key(VK_PAGE_UP, false, 0), KEY_PAGE_UP);
        assert_eq!(normalize_key(VK_PAGE_DOWN, false, 0), KEY_PAGE_DOWN);
        assert_eq!(normalize_key(VK_HOME, false, 0), KEY_HOME);
        assert_eq!(normalize_key(VK_END, false, 0), KEY_END);

        // Цифровой блок: те же цифры и знаки, что и основная клавиатура.
        assert_eq!(
            normalize_key(VK_NUMPAD0 + 3, false, i32::from(b'3')),
            i32::from(b'3')
        );
        assert_eq!(
            normalize_key(VK_NUMPAD_ADD, false, i32::from(b'+')),
            i32::from(b'+')
        );
        assert_eq!(
            normalize_key(VK_NUMPAD_DECIMAL, false, i32::from(b',')),
            i32::from(b'.')
        );

        // Неизвестная клавиша: печатный ASCII берётся у раскладки, остальное — 0.
        assert_eq!(normalize_key(0, false, i32::from(b'x')), i32::from(b'x'));
        assert_eq!(normalize_key(0, false, 0x0438), 0);
        assert_eq!(normalize_key(0, false, 0), 0);
        assert_eq!(normalize_key(0, false, 0xFFFF), 0);

        // Служебные коды не пересекаются с символами, которые сравнивает экран.
        const { assert!(KEY_UP > 127) };
        const { assert!(KEY_PAGE_DOWN > KEY_UP) };
    }
}
