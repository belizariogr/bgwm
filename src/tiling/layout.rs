//! Where each window goes. Pure arithmetic.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Fibonacci layout: every new window takes half of the last one. The first split is side by
/// side, the next one above and below, and so on, always towards the bottom right corner.
pub fn fibonacci(area: Rect, count: usize) -> Vec<Rect> {
    let mut tiles = Vec::with_capacity(count);
    let mut rest = area;
    for index in 0..count {
        if index + 1 == count {
            tiles.push(rest);
            break;
        }
        let mut tile = rest;
        if index % 2 == 0 {
            tile.right = rest.left + (rest.right - rest.left) / 2;
            rest.left = tile.right;
        } else {
            tile.bottom = rest.top + (rest.bottom - rest.top) / 2;
            rest.top = tile.bottom;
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

    #[test]
    fn no_windows_no_tiles() {
        assert!(fibonacci(SCREEN, 0).is_empty());
    }

    #[test]
    fn one_window_takes_everything() {
        assert_eq!(fibonacci(SCREEN, 1), [SCREEN]);
    }

    #[test]
    fn second_window_takes_the_right_half() {
        assert_eq!(
            fibonacci(SCREEN, 2),
            [rect(0, 0, 800, 800), rect(800, 0, 1600, 800)]
        );
    }

    #[test]
    fn third_window_splits_the_second_column() {
        assert_eq!(
            fibonacci(SCREEN, 3),
            [
                rect(0, 0, 800, 800),
                rect(800, 0, 1600, 400),
                rect(800, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn fourth_window_splits_the_third_side_by_side() {
        let tiles = fibonacci(SCREEN, 4);
        assert_eq!(tiles[2], rect(800, 400, 1200, 800));
        assert_eq!(tiles[3], rect(1200, 400, 1600, 800));
    }

    #[test]
    fn tiles_cover_odd_sizes_and_negative_positions() {
        let area = rect(-1367, -51, 0, 718);
        let size = |r: &Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
        for count in 1..8 {
            let tiles = fibonacci(area, count);
            assert_eq!(tiles.len(), count);
            assert_eq!(tiles.iter().map(size).sum::<i64>(), size(&area));
        }
    }
}
