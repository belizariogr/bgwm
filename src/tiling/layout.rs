//! Where each window goes. Pure arithmetic.

use crate::config::TilingSpacing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn shrink(self, margin: u32) -> Self {
        let shortest = (self.right - self.left).min(self.bottom - self.top);
        let margin = fitting(margin, shortest);
        Self {
            left: self.left + margin,
            top: self.top + margin,
            right: self.right - margin,
            bottom: self.bottom - margin,
        }
    }
}

/// Spacing takes at most a quarter of a length, so that something is always left for windows.
fn fitting(spacing: u32, length: i32) -> i32 {
    i32::try_from(spacing)
        .unwrap_or(i32::MAX)
        .min(length.max(0) / 4)
}

/// Where the first half ends and the second one starts.
fn halves(start: i32, end: i32, spacing: u32) -> (i32, i32) {
    let gap = fitting(spacing, end - start);
    let middle = start + (end - start - gap) / 2;
    (middle, middle + gap)
}

/// Fibonacci layout: every new window takes half of the last one. The first split is side by
/// side, the next one above and below, and so on, always towards the bottom right corner.
pub fn fibonacci(area: Rect, count: usize, spacing: TilingSpacing) -> Vec<Rect> {
    let mut tiles = Vec::with_capacity(count);
    let mut rest = area.shrink(spacing.outer);
    for index in 0..count {
        if index + 1 == count {
            tiles.push(rest);
            break;
        }
        let mut tile = rest;
        if index % 2 == 0 {
            (tile.right, rest.left) = halves(rest.left, rest.right, spacing.inner);
        } else {
            (tile.bottom, rest.top) = halves(rest.top, rest.bottom, spacing.inner);
        }
        tiles.push(tile);
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const SCREEN: Rect = rect(0, 0, 1600, 800);
    const NO_SPACING: TilingSpacing = TilingSpacing { outer: 0, inner: 0 };

    #[test]
    fn spacing_around_the_block_and_between_windows() {
        let spacing = TilingSpacing {
            outer: 10,
            inner: 20,
        };
        assert_eq!(fibonacci(SCREEN, 1, spacing), [rect(10, 10, 1590, 790)]);
        assert_eq!(
            fibonacci(SCREEN, 3, spacing),
            [
                rect(10, 10, 790, 790),
                rect(810, 10, 1590, 390),
                rect(810, 410, 1590, 790)
            ]
        );
    }

    #[test]
    fn windows_keep_some_size_with_spacing_that_does_not_fit() {
        let spacing = TilingSpacing {
            outer: u32::MAX,
            inner: u32::MAX,
        };
        for tile in fibonacci(SCREEN, 8, spacing) {
            assert!(tile.right > tile.left && tile.bottom > tile.top, "{tile:?}");
        }
    }

    #[test]
    fn no_windows_no_tiles() {
        assert!(fibonacci(SCREEN, 0, NO_SPACING).is_empty());
    }

    #[test]
    fn one_window_takes_everything() {
        assert_eq!(fibonacci(SCREEN, 1, NO_SPACING), [SCREEN]);
    }

    #[test]
    fn second_window_takes_the_right_half() {
        assert_eq!(
            fibonacci(SCREEN, 2, NO_SPACING),
            [rect(0, 0, 800, 800), rect(800, 0, 1600, 800)]
        );
    }

    #[test]
    fn third_window_splits_the_second_column() {
        assert_eq!(
            fibonacci(SCREEN, 3, NO_SPACING),
            [
                rect(0, 0, 800, 800),
                rect(800, 0, 1600, 400),
                rect(800, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn fourth_window_splits_the_third_side_by_side() {
        let tiles = fibonacci(SCREEN, 4, NO_SPACING);
        assert_eq!(tiles[2], rect(800, 400, 1200, 800));
        assert_eq!(tiles[3], rect(1200, 400, 1600, 800));
    }

    #[test]
    fn tiles_cover_odd_sizes_and_negative_positions() {
        let area = rect(-1367, -51, 0, 718);
        let size = |r: &Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
        for count in 1..8 {
            let tiles = fibonacci(area, count, NO_SPACING);
            assert_eq!(tiles.len(), count);
            assert_eq!(tiles.iter().map(size).sum::<i64>(), size(&area));
        }
    }
}
