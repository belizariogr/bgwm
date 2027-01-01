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
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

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

/// How the space is divided between a window and all the later ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Split {
    /// Part that goes to the window.
    pub share: f64,
    /// Splits alternate between side by side and stacked. This one breaks the alternation, which
    /// goes on from here.
    pub flipped: bool,
}

impl Default for Split {
    fn default() -> Self {
        Self {
            share: 0.5,
            flipped: false,
        }
    }
}

/// Leaves something of both windows to grab with the mouse.
const SMALLEST_SHARE: f64 = 0.1;

/// Where the first part ends and the second one starts.
fn parts(start: i32, end: i32, spacing: u32, share: f64) -> (i32, i32) {
    let gap = fitting(spacing, end - start);
    let middle = start + (f64::from(end - start - gap) * share).round() as i32;
    (middle, middle + gap)
}

/// The tile of window `index` and what is left for the next ones.
fn split(area: Rect, index: usize, spacing: TilingSpacing, splits: &[Split]) -> (Rect, Rect) {
    let (mut tile, mut rest) = (area, area);
    let share = splits.get(index).copied().unwrap_or_default().share;
    if is_side_by_side(splits, index) {
        (tile.right, rest.left) = parts(area.left, area.right, spacing.inner, share);
    } else {
        (tile.bottom, rest.top) = parts(area.top, area.bottom, spacing.inner, share);
    }
    (tile, rest)
}

/// The other direction is stacked. `splits` may hold fewer than there are: the rest are default.
pub fn is_side_by_side(splits: &[Split], index: usize) -> bool {
    let flips = splits.iter().take(index + 1).filter(|split| split.flipped);
    (index + flips.count()) % 2 == 0
}

/// Resizing never changes two opposite edges, and moving always does.
pub fn is_move(from: Rect, to: Rect) -> bool {
    (from.left != to.left && from.right != to.right)
        || (from.top != to.top && from.bottom != to.bottom)
}

/// Changes the splits after the user resized window `index` from `from` to `to`.
pub fn resize(
    area: Rect,
    count: usize,
    spacing: TilingSpacing,
    splits: &mut Vec<Split>,
    index: usize,
    (from, to): (Rect, Rect),
) {
    let horizontal = (from.left != to.left, from.right != to.right);
    let vertical = (from.top != to.top, from.bottom != to.bottom);
    for (side_by_side, moved) in [(true, horizontal), (false, vertical)] {
        if moved == (false, false) {
            continue;
        }
        // The split before the window holds its left or top edge. Its own split holds the
        // opposite edge, which must stay where it is when the first one changes.
        let before = (0..index)
            .rev()
            .find(|split| is_side_by_side(splits, *split) == side_by_side);
        let own =
            (is_side_by_side(splits, index) == side_by_side && index + 1 < count).then_some(index);
        for (changed, ends_at_edge) in [(before.filter(|_| moved.0), false), (own, true)] {
            let Some(changed) = changed else { continue };
            let rest = (0..changed).fold(area.shrink(spacing.outer), |rest, index| {
                split(rest, index, spacing, splits).1
            });
            let (start, end, edge) = match (side_by_side, ends_at_edge) {
                (true, true) => (rest.left, rest.right, to.right),
                (true, false) => (rest.left, rest.right, to.left),
                (false, true) => (rest.top, rest.bottom, to.bottom),
                (false, false) => (rest.top, rest.bottom, to.top),
            };
            let gap = fitting(spacing.inner, end - start);
            let first = if ends_at_edge { edge } else { edge - gap } - start;
            let share = f64::from(first) / f64::from((end - start - gap).max(1));
            if splits.len() <= changed {
                splits.resize(changed + 1, Split::default());
            }
            splits[changed].share = share.clamp(SMALLEST_SHARE, 1.0 - SMALLEST_SHARE);
        }
    }
}

/// Fibonacci layout: every new window takes a part of the last one. The first split is side by
/// side, the next one above and below, and so on, always towards the bottom right corner.
pub fn fibonacci(area: Rect, count: usize, spacing: TilingSpacing, splits: &[Split]) -> Vec<Rect> {
    let mut tiles = Vec::with_capacity(count);
    let mut rest = area.shrink(spacing.outer);
    for index in 0..count {
        if index + 1 == count {
            tiles.push(rest);
            break;
        }
        let (tile, next) = split(rest, index, spacing, splits);
        tiles.push(tile);
        rest = next;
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

    const SPACING: TilingSpacing = TilingSpacing {
        outer: 10,
        inner: 20,
    };

    /// Moves the edges of one window with the mouse and returns the new tiles.
    fn resized(count: usize, index: usize, change: impl Fn(&mut Rect)) -> Vec<Rect> {
        let from = fibonacci(SCREEN, count, SPACING, &[])[index];
        let mut to = from;
        change(&mut to);
        let mut splits = Vec::new();
        resize(SCREEN, count, SPACING, &mut splits, index, (from, to));
        fibonacci(SCREEN, count, SPACING, &splits)
    }

    #[test]
    fn neighbor_follows_from_both_sides() {
        let expected = [rect(10, 10, 1000, 790), rect(1020, 10, 1590, 790)];
        assert_eq!(resized(2, 0, |r| r.right = 1000), expected);
        assert_eq!(resized(2, 1, |r| r.left = 1020), expected);
    }

    #[test]
    fn neighbor_follows_above_and_below() {
        let expected = [
            rect(10, 10, 790, 790),
            rect(810, 10, 1590, 200),
            rect(810, 220, 1590, 790),
        ];
        assert_eq!(resized(3, 1, |r| r.bottom = 200), expected);
        assert_eq!(resized(3, 2, |r| r.top = 220), expected);
    }

    #[test]
    fn a_corner_changes_both_directions() {
        let tiles = resized(3, 2, |r| (r.left, r.top) = (600, 300));
        assert_eq!(
            tiles,
            [
                rect(10, 10, 580, 790),
                rect(600, 10, 1590, 280),
                rect(600, 300, 1590, 790)
            ]
        );
    }

    fn flipped(index: usize) -> Vec<Split> {
        let mut splits = vec![Split::default(); index + 1];
        splits[index].flipped = true;
        splits
    }

    #[test]
    fn flipping_the_first_split_inverts_everything() {
        assert_eq!(
            fibonacci(SCREEN, 3, NO_SPACING, &flipped(0)),
            [
                rect(0, 0, 1600, 400),
                rect(0, 400, 800, 800),
                rect(800, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn flipping_a_later_split_keeps_the_ones_before() {
        assert_eq!(
            fibonacci(SCREEN, 4, NO_SPACING, &flipped(1)),
            [
                rect(0, 0, 800, 800),
                rect(800, 0, 1200, 800),
                rect(1200, 0, 1600, 400),
                rect(1200, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn resizing_follows_flipped_splits() {
        // Three columns: the middle one has a neighbor on each side.
        let mut splits = flipped(1);
        let from = fibonacci(SCREEN, 3, NO_SPACING, &splits)[1];
        let to = Rect { left: 600, ..from };
        resize(SCREEN, 3, NO_SPACING, &mut splits, 1, (from, to));
        assert_eq!(
            fibonacci(SCREEN, 3, NO_SPACING, &splits),
            [
                rect(0, 0, 600, 800),
                rect(600, 0, 1200, 800),
                rect(1200, 0, 1600, 800)
            ]
        );
    }

    #[test]
    fn the_opposite_edge_stays() {
        let before = fibonacci(SCREEN, 4, SPACING, &[])[2];
        let after = resized(4, 2, |r| r.left = 600)[2];
        assert_eq!(
            after,
            Rect {
                left: 600,
                ..before
            }
        );
    }

    #[test]
    fn edges_of_the_screen_do_not_move_and_no_window_disappears() {
        assert_eq!(
            resized(2, 1, |r| r.right = 1200),
            fibonacci(SCREEN, 2, SPACING, &[])
        );
        for right in [-500, 5000] {
            for tile in resized(2, 0, |r| r.right = right) {
                assert!(tile.right - tile.left > 100, "{tile:?}");
            }
        }
    }

    #[test]
    fn moving_a_window_is_not_resizing() {
        let (from, to) = (rect(0, 0, 800, 800), rect(50, 0, 850, 800));
        assert!(is_move(from, to));
        assert!(!is_move(from, Rect { right: 850, ..from }));
        assert!(!is_move(from, from));
    }

    #[test]
    fn spacing_around_the_block_and_between_windows() {
        let spacing = TilingSpacing {
            outer: 10,
            inner: 20,
        };
        assert_eq!(
            fibonacci(SCREEN, 1, spacing, &[]),
            [rect(10, 10, 1590, 790)]
        );
        assert_eq!(
            fibonacci(SCREEN, 3, spacing, &[]),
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
        for tile in fibonacci(SCREEN, 8, spacing, &[]) {
            assert!(tile.right > tile.left && tile.bottom > tile.top, "{tile:?}");
        }
    }

    #[test]
    fn no_windows_no_tiles() {
        assert!(fibonacci(SCREEN, 0, NO_SPACING, &[]).is_empty());
    }

    #[test]
    fn one_window_takes_everything() {
        assert_eq!(fibonacci(SCREEN, 1, NO_SPACING, &[]), [SCREEN]);
    }

    #[test]
    fn second_window_takes_the_right_half() {
        assert_eq!(
            fibonacci(SCREEN, 2, NO_SPACING, &[]),
            [rect(0, 0, 800, 800), rect(800, 0, 1600, 800)]
        );
    }

    #[test]
    fn third_window_splits_the_second_column() {
        assert_eq!(
            fibonacci(SCREEN, 3, NO_SPACING, &[]),
            [
                rect(0, 0, 800, 800),
                rect(800, 0, 1600, 400),
                rect(800, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn fourth_window_splits_the_third_side_by_side() {
        let tiles = fibonacci(SCREEN, 4, NO_SPACING, &[]);
        assert_eq!(tiles[2], rect(800, 400, 1200, 800));
        assert_eq!(tiles[3], rect(1200, 400, 1600, 800));
    }

    #[test]
    fn tiles_cover_odd_sizes_and_negative_positions() {
        let area = rect(-1367, -51, 0, 718);
        let size = |r: &Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
        for count in 1..8 {
            let tiles = fibonacci(area, count, NO_SPACING, &[]);
            assert_eq!(tiles.len(), count);
            assert_eq!(tiles.iter().map(size).sum::<i64>(), size(&area));
        }
    }
}
