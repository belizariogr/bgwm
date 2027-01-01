//! Where each window goes. Pure arithmetic.

use std::collections::HashMap;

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

    pub fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    /// The pixel in the middle.
    pub fn middle(&self) -> Self {
        let (x, y) = ((self.left + self.right) / 2, (self.top + self.bottom) / 2);
        Self {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        }
    }

    /// Two thirds of the width and of the height, in the middle.
    pub fn center(&self) -> Self {
        let (x, y) = ((self.right - self.left) / 6, (self.bottom - self.top) / 6);
        Self {
            left: self.left + x,
            top: self.top + y,
            right: self.right - x,
            bottom: self.bottom - y,
        }
    }

    /// Start and end in one direction.
    fn range(&self, direction: Direction) -> (i32, i32) {
        match direction {
            Direction::SideBySide => (self.left, self.right),
            Direction::Stacked => (self.top, self.bottom),
        }
    }
}

/// Spacing takes at most a quarter of a length, so that something is always left for windows.
fn fitting(spacing: u32, length: i32) -> i32 {
    i32::try_from(spacing)
        .unwrap_or(i32::MAX)
        .min(length.max(0) / 4)
}

/// Resizing never changes two opposite edges, and moving always does.
pub fn is_move(from: Rect, to: Rect) -> bool {
    (from.left != to.left && from.right != to.right)
        || (from.top != to.top && from.bottom != to.bottom)
}

/// How the two parts of a split are placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    SideBySide,
    Stacked,
}

impl Direction {
    pub fn other(self) -> Self {
        match self {
            Self::SideBySide => Self::Stacked,
            Self::Stacked => Self::SideBySide,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// The nearest of `others` on one side of `from`. Of those equally near, the one that shares most
/// of the edge, and then the first.
pub fn neighbor(
    from: Rect,
    side: Side,
    others: impl Iterator<Item = (isize, Rect)>,
) -> Option<isize> {
    let (along, across) = match side {
        Side::Left | Side::Right => (Direction::SideBySide, Direction::Stacked),
        Side::Up | Side::Down => (Direction::Stacked, Direction::SideBySide),
    };
    let (start, end) = from.range(along);
    let (first, last) = from.range(across);
    others
        .filter_map(|(hwnd, place)| {
            let (other_start, other_end) = place.range(along);
            let distance = match side {
                Side::Left | Side::Up => start - other_end,
                Side::Right | Side::Down => other_start - end,
            };
            let (other_first, other_last) = place.range(across);
            let shared = last.min(other_last) - first.max(other_first);
            (distance >= 0 && shared > 0).then_some((hwnd, (distance, -shared, other_first)))
        })
        .min_by_key(|(_, order)| *order)
        .map(|(hwnd, _)| hwnd)
}

const FIRST_DIRECTION: Direction = Direction::SideBySide;
/// Leaves something of both parts to grab with the mouse.
const SMALLEST_SHARE: f64 = 0.1;
/// What a hotkey adds to the share of a window.
const SHARE_STEP: f64 = 0.05;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Window(isize),
    Split(Box<Split>),
}

#[derive(Debug, Clone, PartialEq)]
struct Split {
    /// Size of the first part, from 0 to 1.
    share: f64,
    /// Chosen by the user. Otherwise it is the other one than that of the split around it.
    chosen: Option<Direction>,
    first: Node,
    second: Node,
}

impl Split {
    /// `expected` is the direction it has if the user did not choose one.
    fn direction(&self, expected: Direction) -> Direction {
        self.chosen.unwrap_or(expected)
    }

    fn parts(&self, area: Rect, direction: Direction, gap: u32) -> (Rect, Rect) {
        let (start, end) = area.range(direction);
        let gap = fitting(gap, end - start);
        let middle = start + (f64::from(end - start - gap) * self.share).round() as i32;
        let (mut first, mut second) = (area, area);
        match direction {
            Direction::SideBySide => (first.right, second.left) = (middle, middle + gap),
            Direction::Stacked => (first.bottom, second.top) = (middle, middle + gap),
        }
        (first, second)
    }
}

/// Windows of one monitor. Hidden ones keep their place, and the others share their space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout(Option<Node>);

/// What is needed to turn a layout into rectangles.
pub struct Screen<'a> {
    pub area: Rect,
    pub spacing: TilingSpacing,
    pub is_shown: &'a dyn Fn(isize) -> bool,
}

impl Layout {
    /// From left to right and from top to bottom.
    pub fn windows(&self) -> Vec<isize> {
        let mut windows = Vec::new();
        if let Some(root) = &self.0 {
            root.collect(&mut windows);
        }
        windows
    }

    /// Fibonacci: every new window takes half of the last one. The first split is side by side,
    /// the next one stacked, and so on, always towards the bottom right corner.
    pub fn push(&mut self, hwnd: isize) {
        let Some(mut last) = self.0.as_mut() else {
            self.0 = Some(Node::Window(hwnd));
            return;
        };
        while let Node::Split(split) = last {
            last = &mut split.second;
        }
        last.split(hwnd, None);
    }

    /// The other part of its split takes the space.
    pub fn remove(&mut self, hwnd: isize) {
        self.0 = self.0.take().and_then(|root| root.without(hwnd));
    }

    /// Removes the windows that are not in `windows` and adds the new ones, in that order.
    pub fn update(&mut self, windows: &[isize]) {
        let known = self.windows();
        for hwnd in known.iter().filter(|hwnd| !windows.contains(hwnd)) {
            self.remove(*hwnd);
        }
        for hwnd in windows.iter().filter(|hwnd| !known.contains(hwnd)) {
            self.push(*hwnd);
        }
    }

    /// Each takes the place of the other. One of them may be in another layout.
    pub fn swap(&mut self, one: isize, other: isize) {
        if let Some(root) = &mut self.0 {
            root.swap(one, other);
        }
    }

    /// Like `swap`, but each takes its size along, in the direction of the split between them.
    /// Returns false if no split is between them.
    pub fn swap_with_sizes(&mut self, one: isize, other: isize, screen: &Screen) -> bool {
        let Some(direction) = self.direction_between(one, other, screen) else {
            return false;
        };
        let sizes: HashMap<isize, i32> = self
            .places(screen)
            .into_iter()
            .map(|(hwnd, place)| {
                let (start, end) = place.range(direction);
                (hwnd, end - start)
            })
            .collect();
        self.swap(one, other);
        let Some(mut node) = self.0.as_mut() else {
            return false;
        };
        let mut expected = FIRST_DIRECTION;
        // Splits around both of them stay as they are.
        while let Node::Split(split) = node {
            let is_first = split.part_with(one).1;
            if split.part_with(other).1 != is_first {
                split.fit(&sizes, (one, other), direction, expected, screen);
                break;
            }
            if split.is_visible(screen) {
                expected = split.direction(expected).other();
            }
            node = if is_first {
                &mut split.first
            } else {
                &mut split.second
            };
        }
        true
    }

    /// Takes `hwnd` from its place and gives it the second half of `target`.
    pub fn divide(&mut self, target: isize, hwnd: isize, direction: Direction) {
        if target == hwnd {
            return;
        }
        self.remove(hwnd);
        if let Some(target) = self.0.as_mut().and_then(|root| root.find(target)) {
            target.split(hwnd, Some(direction));
        }
    }

    /// Inverts the split that the window shares with its neighbor.
    pub fn flip(&mut self, hwnd: isize, screen: &Screen) {
        let Some(mut node) = self.0.as_mut().filter(|root| root.contains(hwnd)) else {
            return;
        };
        let mut expected = FIRST_DIRECTION;
        while let Node::Split(split) = node {
            let is_visible = split.is_visible(screen);
            let direction = split.direction(expected);
            let (part, is_first) = split.part_with(hwnd);
            // Splits with a hidden part do not divide anything now.
            if is_visible && !part.has_visible_split(hwnd, screen) {
                split.chosen = Some(direction.other());
                return;
            }
            if is_visible {
                expected = direction.other();
            }
            node = if is_first {
                &mut split.first
            } else {
                &mut split.second
            };
        }
    }

    /// Moves the edge between a window and its neighbor: the width changes if they are side by side,
    /// and the height if they are stacked.
    pub fn grow(&mut self, hwnd: isize, larger: bool, screen: &Screen) {
        let step = if larger { SHARE_STEP } else { -SHARE_STEP };
        if let Some(root) = self.0.as_mut().filter(|root| root.contains(hwnd)) {
            root.grow(hwnd, step, screen);
        }
    }

    /// Direction of the split between two visible windows.
    pub fn direction_between(
        &self,
        one: isize,
        other: isize,
        screen: &Screen,
    ) -> Option<Direction> {
        let mut node = self
            .0
            .as_ref()
            .filter(|root| one != other && root.contains(one) && root.contains(other))?;
        let mut expected = FIRST_DIRECTION;
        while let Node::Split(split) = node {
            let (part, is_first) = split.part_with(one);
            if split.part_with(other).1 != is_first {
                return Some(split.direction(expected));
            }
            if split.is_visible(screen) {
                expected = split.direction(expected).other();
            }
            node = part;
        }
        None
    }

    /// Place of each visible window.
    pub fn places(&self, screen: &Screen) -> Vec<(isize, Rect)> {
        let mut places = Vec::new();
        if let Some(root) = self.0.as_ref().filter(|root| root.is_shown(screen)) {
            let area = screen.area.shrink(screen.spacing.outer);
            root.place(area, FIRST_DIRECTION, screen, &mut places);
        }
        places
    }

    /// The user moved edges of a window from `from` to `to`.
    pub fn resize(&mut self, hwnd: isize, (from, to): (Rect, Rect), screen: &Screen) {
        // The window may be larger than its place, so the edges that did not move come from there.
        let place = self
            .places(screen)
            .into_iter()
            .find(|(other, _)| *other == hwnd);
        let (Some((_, place)), Some(root)) = (place, self.0.as_mut()) else {
            return;
        };
        let area = screen.area.shrink(screen.spacing.outer);
        for direction in [Direction::SideBySide, Direction::Stacked] {
            let (from, to, place) = (
                from.range(direction),
                to.range(direction),
                place.range(direction),
            );
            if from != to {
                let edges = (
                    if from.0 == to.0 { place.0 } else { to.0 },
                    if from.1 == to.1 { place.1 } else { to.1 },
                );
                root.resize(hwnd, edges, direction, (area, FIRST_DIRECTION), screen);
            }
        }
    }
}

impl Node {
    fn collect(&self, windows: &mut Vec<isize>) {
        match self {
            Self::Window(hwnd) => windows.push(*hwnd),
            Self::Split(split) => {
                split.first.collect(windows);
                split.second.collect(windows);
            }
        }
    }

    fn any(&self, test: &dyn Fn(isize) -> bool) -> bool {
        match self {
            Self::Window(hwnd) => test(*hwnd),
            Self::Split(split) => split.first.any(test) || split.second.any(test),
        }
    }

    fn contains(&self, hwnd: isize) -> bool {
        self.any(&|other| other == hwnd)
    }

    fn is_shown(&self, screen: &Screen) -> bool {
        self.any(screen.is_shown)
    }

    fn find(&mut self, hwnd: isize) -> Option<&mut Node> {
        match self {
            Self::Window(other) => (*other == hwnd).then_some(self),
            Self::Split(split) => {
                let Split { first, second, .. } = &mut **split;
                first.find(hwnd).or_else(|| second.find(hwnd))
            }
        }
    }

    fn swap(&mut self, one: isize, other: isize) {
        match self {
            Self::Window(hwnd) if *hwnd == one => *hwnd = other,
            Self::Window(hwnd) if *hwnd == other => *hwnd = one,
            Self::Window(_) => {}
            Self::Split(split) => {
                split.first.swap(one, other);
                split.second.swap(one, other);
            }
        }
    }

    fn without(self, hwnd: isize) -> Option<Node> {
        match self {
            Self::Window(other) => (other != hwnd).then_some(self),
            Self::Split(split) => {
                let Split {
                    share,
                    chosen,
                    first,
                    second,
                } = *split;
                match (first.without(hwnd), second.without(hwnd)) {
                    (Some(first), Some(second)) => Some(Self::Split(Box::new(Split {
                        share,
                        chosen,
                        first,
                        second,
                    }))),
                    (first, second) => first.or(second),
                }
            }
        }
    }

    /// Gives half of the space to a new window.
    fn split(&mut self, hwnd: isize, chosen: Option<Direction>) {
        let first = std::mem::replace(self, Self::Window(hwnd));
        *self = Self::Split(Box::new(Split {
            share: 0.5,
            chosen,
            first,
            second: Self::Window(hwnd),
        }));
    }

    fn place(
        &self,
        area: Rect,
        expected: Direction,
        screen: &Screen,
        places: &mut Vec<(isize, Rect)>,
    ) {
        match self {
            Self::Window(hwnd) => places.push((*hwnd, area)),
            Self::Split(split) if split.is_visible(screen) => {
                let direction = split.direction(expected);
                let (first, second) = split.parts(area, direction, screen.spacing.inner);
                split.first.place(first, direction.other(), screen, places);
                split
                    .second
                    .place(second, direction.other(), screen, places);
            }
            Self::Split(split) => {
                let shown = if split.first.is_shown(screen) {
                    &split.first
                } else {
                    &split.second
                };
                shown.place(area, expected, screen, places);
            }
        }
    }

    /// Puts both edges of the window at `edges`, where splits hold them. The outer split comes
    /// first, as it moves what is inside. An edge that did not move must stay where it is then.
    fn resize(
        &mut self,
        hwnd: isize,
        edges: (i32, i32),
        direction: Direction,
        (area, expected): (Rect, Direction),
        screen: &Screen,
    ) {
        let Self::Split(split) = self else {
            return;
        };
        let (_, is_first) = split.part_with(hwnd);
        let (mut area, mut inside) = (area, expected);
        if split.is_visible(screen) {
            let own = split.direction(expected);
            inside = own.other();
            let holds_edge = own == direction
                && !split
                    .part_with(hwnd)
                    .0
                    .holds_edge(hwnd, is_first, direction, inside, screen);
            if holds_edge {
                let (start, end) = area.range(direction);
                let gap = fitting(screen.spacing.inner, end - start);
                let size = if is_first {
                    edges.1 - start
                } else {
                    edges.0 - gap - start
                };
                split.share = (f64::from(size) / f64::from((end - start - gap).max(1)))
                    .clamp(SMALLEST_SHARE, 1.0 - SMALLEST_SHARE);
            }
            let (first, second) = split.parts(area, own, screen.spacing.inner);
            area = if is_first { first } else { second };
        }
        let part = if is_first {
            &mut split.first
        } else {
            &mut split.second
        };
        part.resize(hwnd, edges, direction, (area, inside), screen);
    }

    /// Gives windows their `sizes` in one direction, and returns the size that this needs.
    fn fit(
        &mut self,
        sizes: &HashMap<isize, i32>,
        swapped: (isize, isize),
        direction: Direction,
        expected: Direction,
        screen: &Screen,
    ) -> i32 {
        match self {
            Self::Window(hwnd) => sizes.get(hwnd).copied().unwrap_or(0),
            Self::Split(split) => split.fit(sizes, swapped, direction, expected, screen),
        }
    }

    /// Changes the closest visible split. Returns false if there is none.
    fn grow(&mut self, hwnd: isize, step: f64, screen: &Screen) -> bool {
        let Self::Split(split) = self else {
            return false;
        };
        let is_visible = split.is_visible(screen);
        let is_first = split.part_with(hwnd).1;
        let part = if is_first {
            &mut split.first
        } else {
            &mut split.second
        };
        if part.grow(hwnd, step, screen) {
            return true;
        }
        if !is_visible {
            return false;
        }
        let step = if is_first { step } else { -step };
        split.share = (split.share + step).clamp(SMALLEST_SHARE, 1.0 - SMALLEST_SHARE);
        true
    }

    /// Whether the window shares some of this space with another visible one.
    fn has_visible_split(&self, hwnd: isize, screen: &Screen) -> bool {
        match self {
            Self::Window(_) => false,
            Self::Split(split) => {
                split.is_visible(screen) || split.part_with(hwnd).0.has_visible_split(hwnd, screen)
            }
        }
    }

    /// Whether a split in here holds the end of the window, or its start if not `end`.
    fn holds_edge(
        &self,
        hwnd: isize,
        end: bool,
        direction: Direction,
        expected: Direction,
        screen: &Screen,
    ) -> bool {
        let Self::Split(split) = self else {
            return false;
        };
        let (part, is_first) = split.part_with(hwnd);
        if !split.is_visible(screen) {
            return part.holds_edge(hwnd, end, direction, expected, screen);
        }
        let own = split.direction(expected);
        (own == direction && is_first == end)
            || part.holds_edge(hwnd, end, direction, own.other(), screen)
    }
}

impl Split {
    /// See `Node::fit`.
    fn fit(
        &mut self,
        sizes: &HashMap<isize, i32>,
        swapped: (isize, isize),
        direction: Direction,
        expected: Direction,
        screen: &Screen,
    ) -> i32 {
        if !self.is_visible(screen) {
            let shown = if self.first.is_shown(screen) {
                &mut self.first
            } else {
                &mut self.second
            };
            return shown.fit(sizes, swapped, direction, expected, screen);
        }
        let own = self.direction(expected);
        let first = self
            .first
            .fit(sizes, swapped, direction, own.other(), screen);
        let second = self
            .second
            .fit(sizes, swapped, direction, own.other(), screen);
        if own == direction {
            let size = first + second;
            self.share = (f64::from(first) / f64::from(size.max(1)))
                .clamp(SMALLEST_SHARE, 1.0 - SMALLEST_SHARE);
            return size + fitting(screen.spacing.inner, size);
        }
        // Both parts have the same size in this direction: the swapped window decides it.
        if self.second.contains(swapped.0) || self.second.contains(swapped.1) {
            second
        } else {
            first
        }
    }

    /// Whether it separates something. If one part is hidden, the other takes everything.
    fn is_visible(&self, screen: &Screen) -> bool {
        self.first.is_shown(screen) && self.second.is_shown(screen)
    }

    /// The part where the window is, and whether it is the first one.
    fn part_with(&self, hwnd: isize) -> (&Node, bool) {
        if self.first.contains(hwnd) {
            (&self.first, true)
        } else {
            (&self.second, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{SideBySide, Stacked};

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const AREA: Rect = rect(0, 0, 1600, 800);

    fn screen(outer: u32, inner: u32) -> Screen<'static> {
        Screen {
            area: AREA,
            spacing: TilingSpacing { outer, inner },
            is_shown: &|_| true,
        }
    }

    fn plain() -> Screen<'static> {
        screen(0, 0)
    }

    /// Windows 1, 2, 3...
    fn layout(count: isize) -> Layout {
        let mut layout = Layout::default();
        layout.update(&(1..=count).collect::<Vec<_>>());
        layout
    }

    fn rects(layout: &Layout, screen: &Screen) -> Vec<Rect> {
        layout.places(screen).into_iter().map(|(_, r)| r).collect()
    }

    /// Changes the edges of one window with the mouse and returns the new places.
    fn resized(count: isize, hwnd: isize, change: impl Fn(&mut Rect)) -> Vec<Rect> {
        let screen = screen(10, 20);
        let mut layout = layout(count);
        let from = rects(&layout, &screen)[hwnd as usize - 1];
        let mut to = from;
        change(&mut to);
        layout.resize(hwnd, (from, to), &screen);
        rects(&layout, &screen)
    }

    #[test]
    fn fibonacci() {
        assert!(layout(0).places(&plain()).is_empty());
        assert_eq!(rects(&layout(1), &plain()), [AREA]);
        assert_eq!(
            rects(&layout(2), &plain()),
            [rect(0, 0, 800, 800), rect(800, 0, 1600, 800)]
        );
        assert_eq!(
            rects(&layout(4), &plain()),
            [
                rect(0, 0, 800, 800),
                rect(800, 0, 1600, 400),
                rect(800, 400, 1200, 800),
                rect(1200, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn places_cover_odd_sizes_and_negative_positions() {
        let area = rect(-1367, -51, 0, 718);
        let size = |r: &Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
        for count in 1..8 {
            let places = rects(&layout(count), &Screen { area, ..plain() });
            assert_eq!(places.iter().map(size).sum::<i64>(), size(&area));
        }
    }

    #[test]
    fn spacing_around_the_block_and_between_windows() {
        assert_eq!(
            rects(&layout(3), &screen(10, 20)),
            [
                rect(10, 10, 790, 790),
                rect(810, 10, 1590, 390),
                rect(810, 410, 1590, 790)
            ]
        );
        for place in rects(&layout(8), &screen(u32::MAX, u32::MAX)) {
            assert!(
                place.right > place.left && place.bottom > place.top,
                "{place:?}"
            );
        }
    }

    #[test]
    fn closing_leaves_the_same_as_if_the_window_never_opened() {
        let mut three = layout(3);
        three.remove(1);
        assert_eq!(rects(&three, &plain()), rects(&layout(2), &plain()));
        assert_eq!(three.windows(), [2, 3]);
        three.update(&[]);
        assert!(three.windows().is_empty());
    }

    #[test]
    fn with_one_window_left_everything_starts_again() {
        let mut two = layout(2);
        two.divide(1, 2, Stacked);
        two.update(&[1]);
        two.update(&[1, 2]);
        assert_eq!(two, layout(2));
    }

    #[test]
    fn hidden_window_keeps_its_place() {
        let mut two = layout(3);
        two.divide(1, 2, Stacked);
        let hidden = Screen {
            is_shown: &|hwnd| hwnd != 1,
            ..plain()
        };
        assert_eq!(
            two.places(&hidden),
            [(2, rect(0, 0, 800, 800)), (3, rect(800, 0, 1600, 800))]
        );
        assert_eq!(rects(&two, &plain())[0], rect(0, 0, 800, 400));
    }

    #[test]
    fn center_and_overlap() {
        let screen = rect(-600, 0, 0, 300);
        assert_eq!(screen.center(), rect(-500, 50, -100, 250));
        assert!(screen.overlaps(&rect(-10, 290, 50, 400)));
        assert!(!screen.overlaps(&rect(0, 0, 50, 50)));
    }

    #[test]
    fn nearest_neighbor_on_each_side() {
        // 1 | (2 / (3 | 4))
        let places = layout(4).places(&plain());
        let next = |hwnd: isize, side| {
            let from = places.iter().find(|(other, _)| *other == hwnd).unwrap().1;
            neighbor(from, side, places.iter().copied())
        };
        assert_eq!(next(1, Side::Right), Some(2));
        assert_eq!(next(1, Side::Left), None);
        assert_eq!(next(1, Side::Down), None);
        assert_eq!(next(2, Side::Down), Some(3));
        assert_eq!(next(2, Side::Left), Some(1));
        assert_eq!(next(4, Side::Left), Some(3));
        assert_eq!(next(4, Side::Up), Some(2));

        // From the middle of a floating window over the first two.
        let middle = rect(300, 100, 900, 300).middle();
        assert_eq!(middle, rect(600, 200, 601, 201));
        let all = || places.iter().copied();
        assert_eq!(neighbor(middle, Side::Right, all()), Some(2));
    }

    #[test]
    fn flipping_changes_only_the_closest_visible_split() {
        let mut three = layout(3);
        three.flip(3, &plain());
        let direction =
            |layout: &Layout, one, other| layout.direction_between(one, other, &plain());
        assert_eq!(direction(&three, 2, 3), Some(Direction::SideBySide));
        assert_eq!(direction(&three, 1, 2), Some(Direction::SideBySide));
        three.flip(2, &plain());
        assert_eq!(rects(&three, &plain()), rects(&layout(3), &plain()));

        // With 3 hidden, the split around 2 is the one with 1.
        let only_two = Screen {
            is_shown: &|hwnd| hwnd != 3,
            ..plain()
        };
        three.flip(2, &only_two);
        assert_eq!(
            three.direction_between(1, 2, &only_two),
            Some(Direction::Stacked)
        );

        let mut one = layout(1);
        one.flip(1, &plain());
        assert_eq!(one, layout(1));
    }

    #[test]
    fn growing_and_shrinking_towards_the_neighbor() {
        let size = |layout: &Layout, hwnd: isize| {
            let places = layout.places(&plain());
            let place = places.iter().find(|(other, _)| *other == hwnd).unwrap().1;
            (place.right - place.left, place.bottom - place.top)
        };
        let mut three = layout(3);
        let (width, height) = size(&three, 3);
        three.grow(3, true, &plain());
        let larger = size(&three, 3);
        assert!(larger.0 == width && larger.1 > height);
        three.grow(3, false, &plain());
        assert_eq!(size(&three, 3), (width, height));

        // The neighbor of the first one is beside it.
        let before = size(&three, 1);
        three.grow(1, true, &plain());
        assert!(size(&three, 1).0 > before.0 && size(&three, 1).1 == before.1);

        for _ in 0..30 {
            three.grow(1, true, &plain());
        }
        assert!(size(&three, 2).0 > 0);

        let mut one = layout(1);
        one.grow(1, true, &plain());
        assert_eq!(one, layout(1));
    }

    #[test]
    fn swapping_exchanges_places() {
        let mut three = layout(3);
        three.swap(1, 3);
        assert_eq!(three.windows(), [3, 2, 1]);
        three.swap(3, 1);
        assert_eq!(three, layout(3));
    }

    fn sizes(layout: &Layout, screen: &Screen, direction: Direction) -> Vec<(isize, i32)> {
        layout
            .places(screen)
            .into_iter()
            .map(|(hwnd, place)| {
                let (start, end) = place.range(direction);
                (hwnd, end - start)
            })
            .collect()
    }

    #[test]
    fn swapped_windows_take_their_sizes_along() {
        let screen = screen(8, 8);
        for direction in [Direction::SideBySide, Direction::Stacked] {
            let mut two = layout(1);
            two.0.as_mut().unwrap().split(2, Some(direction));
            if let Some(Node::Split(split)) = &mut two.0 {
                split.share = 0.3;
            }
            let before = two.clone();
            let mut expected = sizes(&two, &screen, direction);
            expected.reverse();
            assert!(two.swap_with_sizes(1, 2, &screen));
            assert_eq!(sizes(&two, &screen, direction), expected);
            assert!(two.swap_with_sizes(1, 2, &screen));
            assert_eq!(two.places(&screen), before.places(&screen));
        }
    }

    #[test]
    fn swapping_with_a_window_of_a_column_keeps_the_width() {
        let screen = screen(8, 8);
        let mut three = layout(3);
        if let Some(Node::Split(split)) = &mut three.0 {
            split.share = 0.3;
        }
        let width = |layout: &Layout, hwnd: isize| {
            let all = sizes(layout, &screen, Direction::SideBySide);
            all.into_iter().find(|(other, _)| *other == hwnd).unwrap().1
        };
        let (narrow, wide) = (width(&three, 1), width(&three, 2));
        assert!(narrow < wide);
        assert!(three.swap_with_sizes(1, 2, &screen));
        assert_eq!(three.windows(), [2, 1, 3]);
        assert_eq!(
            [2, 1, 3].map(|hwnd| width(&three, hwnd)),
            [wide, narrow, narrow]
        );
    }

    #[test]
    fn swapping_in_a_row_of_three_keeps_every_width() {
        let screen = screen(8, 8);
        let mut row = layout(2);
        row.divide(2, 3, Direction::SideBySide);
        let mut before = sizes(&row, &screen, Direction::SideBySide);
        assert!(row.swap_with_sizes(1, 3, &screen));
        before.reverse();
        assert_eq!(sizes(&row, &screen, Direction::SideBySide), before);
        assert!(!row.swap_with_sizes(1, 9, &screen));
    }

    #[test]
    fn dividing_between_two_windows_inverts_their_split() {
        // Either one goes to the second half of the other.
        for (target, hwnd) in [(1, 2), (2, 1)] {
            let mut two = layout(2);
            two.divide(target, hwnd, Stacked);
            let stacked = [
                (target, rect(0, 0, 1600, 400)),
                (hwnd, rect(0, 400, 1600, 800)),
            ];
            assert_eq!(two.places(&plain()), stacked);
            assert_eq!(two.direction_between(1, 2, &plain()), Some(Stacked));
            two.divide(target, hwnd, SideBySide);
            assert_eq!(two.windows(), [target, hwnd]);
            assert_eq!(two.direction_between(1, 2, &plain()), Some(SideBySide));
        }
    }

    #[test]
    fn dividing_any_block_changes_only_that_block() {
        let mut three = layout(3);
        three.divide(1, 3, Stacked);
        assert_eq!(
            three.places(&plain()),
            [
                (1, rect(0, 0, 800, 400)),
                (3, rect(0, 400, 800, 800)),
                (2, rect(800, 0, 1600, 800))
            ]
        );
        // The next window still goes to the last place.
        three.push(4);
        assert_eq!(three.windows(), [1, 3, 2, 4]);
    }

    #[test]
    fn windows_after_a_divided_block_alternate_from_it() {
        let mut two = layout(2);
        two.divide(1, 2, Stacked);
        two.push(3);
        assert_eq!(
            rects(&two, &plain()),
            [
                rect(0, 0, 1600, 400),
                rect(0, 400, 800, 800),
                rect(800, 400, 1600, 800)
            ]
        );
    }

    #[test]
    fn neighbor_follows_from_both_sides() {
        let expected = [rect(10, 10, 1000, 790), rect(1020, 10, 1590, 790)];
        assert_eq!(resized(2, 1, |r| r.right = 1000), expected);
        assert_eq!(resized(2, 2, |r| r.left = 1020), expected);
    }

    #[test]
    fn neighbor_follows_above_and_below() {
        let expected = [
            rect(10, 10, 790, 790),
            rect(810, 10, 1590, 200),
            rect(810, 220, 1590, 790),
        ];
        assert_eq!(resized(3, 2, |r| r.bottom = 200), expected);
        assert_eq!(resized(3, 3, |r| r.top = 220), expected);
    }

    #[test]
    fn a_corner_changes_both_directions() {
        assert_eq!(
            resized(3, 3, |r| (r.left, r.top) = (600, 300)),
            [
                rect(10, 10, 580, 790),
                rect(600, 10, 1590, 280),
                rect(600, 300, 1590, 790)
            ]
        );
    }

    #[test]
    fn the_opposite_edge_stays() {
        let before = rects(&layout(4), &screen(10, 20))[2];
        let after = resized(4, 3, |r| r.left = 600)[2];
        assert_eq!(
            after,
            Rect {
                left: 600,
                ..before
            }
        );
    }

    #[test]
    fn chosen_direction_stays_when_other_windows_hide_and_return() {
        let mut three = layout(3);
        three.divide(2, 3, Stacked);
        for hidden in [0, 1] {
            let screen = Screen {
                is_shown: &|hwnd| hwnd != hidden,
                ..plain()
            };
            assert_eq!(three.direction_between(2, 3, &screen), Some(Stacked));
        }
        three.remove(1);
        assert_eq!(three.direction_between(2, 3, &plain()), Some(Stacked));
    }

    #[test]
    fn resizing_ignores_the_other_edge_of_a_window_larger_than_its_place() {
        let mut four = layout(4);
        let from = rect(800, 400, 1300, 800);
        let to = Rect { left: 700, ..from };
        four.resize(3, (from, to), &plain());
        let places = rects(&four, &plain());
        assert_eq!(places[2], rect(700, 400, 1200, 800));
        assert_eq!(places[3], rect(1200, 400, 1600, 800));
    }

    #[test]
    fn resizing_inside_a_divided_block() {
        let mut three = layout(3);
        three.divide(1, 3, Stacked);
        let from = rect(0, 400, 800, 800);
        let to = rect(0, 300, 800, 800);
        three.resize(3, (from, to), &plain());
        three.resize(3, (to, Rect { right: 1000, ..to }), &plain());
        assert_eq!(
            three.places(&plain()),
            [
                (1, rect(0, 0, 1000, 300)),
                (3, rect(0, 300, 1000, 800)),
                (2, rect(1000, 0, 1600, 800))
            ]
        );
    }

    #[test]
    fn edges_of_the_screen_do_not_move_and_no_window_disappears() {
        assert_eq!(
            resized(2, 2, |r| r.right = 1200),
            rects(&layout(2), &screen(10, 20))
        );
        for right in [-500, 5000] {
            for place in resized(2, 1, |r| r.right = right) {
                assert!(place.right - place.left > 100, "{place:?}");
            }
        }
    }

    #[test]
    fn moving_a_window_is_not_resizing() {
        let from = rect(0, 0, 800, 800);
        assert!(is_move(from, rect(50, 0, 850, 800)));
        assert!(!is_move(from, Rect { right: 850, ..from }));
        assert!(!is_move(from, from));
    }
}
