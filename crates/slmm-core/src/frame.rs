//! Сравнение двух кадров: минимальный прямоугольник, который реально изменился.
//! На нём построена частичная перерисовка консоли.
//!
//! Порт `src/core/frame.h`. Предикат сравнения стал параметром функции, поэтому
//! `diff_rect` работает и для клеток, и для строк, и для любых снимков экрана.

/// Прямоугольник в клетках, координаты включительно и 1-based. Пустой
/// прямоугольник — значение по умолчанию (`x1 < x0`), как и в C++.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const EMPTY: Self = Self {
        x0: 0,
        y0: 0,
        x1: -1,
        y1: -1,
    };

    pub const fn is_empty(&self) -> bool {
        self.x1 < self.x0 || self.y1 < self.y0
    }

    pub const fn width(&self) -> i32 {
        if self.is_empty() {
            0
        } else {
            self.x1 - self.x0 + 1
        }
    }

    pub const fn height(&self) -> i32 {
        if self.is_empty() {
            0
        } else {
            self.y1 - self.y0 + 1
        }
    }
}

impl Default for Rect {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Прямоугольник, который изменился между кадрами, с произвольным предикатом
/// равенства клеток. Пустой `Rect` — кадры совпадают.
///
/// Кадры — плоские срезы строкой по `width` клеток; недостающие клетки
/// пропускаются, поэтому функция не паникует на неполном снимке.
pub fn diff_rect_by<T, F>(front: &[T], back: &[T], width: usize, height: usize, equal: F) -> Rect
where
    F: Fn(&T, &T) -> bool,
{
    let mut rect = Rect::EMPTY;
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let index = row + x;
            let (Some(before), Some(after)) = (front.get(index), back.get(index)) else {
                continue;
            };
            if equal(before, after) {
                continue;
            }
            let x = x as i32;
            let y = y as i32;
            if rect.is_empty() {
                rect = Rect {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                };
            } else {
                rect.x0 = rect.x0.min(x);
                rect.x1 = rect.x1.max(x);
                rect.y0 = rect.y0.min(y);
                rect.y1 = rect.y1.max(y);
            }
        }
    }
    rect
}

/// То же для клеток, которые просто сравниваются на равенство.
pub fn diff_rect<T: PartialEq>(front: &[T], back: &[T], width: usize, height: usize) -> Rect {
    diff_rect_by(front, back, width, height, |a, b| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_changed_box() {
        let width = 4;
        let height = 3;
        let front = vec![0u8; width * height];
        let mut back = front.clone();

        assert!(diff_rect(&front, &back, width, height).is_empty());

        back[width + 2] = 1;
        let rect = diff_rect(&front, &back, width, height);
        assert_eq!(rect.x0, 2);
        assert_eq!(rect.x1, 2);
        assert_eq!(rect.y0, 1);
        assert_eq!(rect.y1, 1);
        assert_eq!(rect.width(), 1);
        assert_eq!(rect.height(), 1);
    }

    #[test]
    fn box_grows_to_cover_all_changes() {
        let width = 5;
        let height = 5;
        let front = vec![0u8; width * height];
        let mut back = front.clone();
        back[0] = 1; // (0,0)
        back[4] = 1; // (4,0)
        back[4 * width + 3] = 1; // (3,4)

        let rect = diff_rect(&front, &back, width, height);
        assert_eq!((rect.x0, rect.y0, rect.x1, rect.y1), (0, 0, 4, 4));
        assert_eq!(rect.width(), 5);
        assert_eq!(rect.height(), 5);
    }

    #[test]
    fn short_snapshots_do_not_panic() {
        let front = vec![0u8, 1];
        let back = vec![1u8];
        // Ширина 3 при двух клетках: недостающие просто пропускаются.
        assert_eq!(diff_rect(&front, &back, 3, 2).width(), 1);
    }

    #[test]
    fn predicate_can_ignore_cells() {
        let front = [1i32, 2, 3];
        let back = [9i32, 2, 3];
        // Сравнение только по чётности: 1 и 9 обе нечётные — кадры «совпадают».
        let rect = diff_rect_by(&front, &back, 3, 1, |a, b| a % 2 == b % 2);
        assert!(rect.is_empty());
    }
}
