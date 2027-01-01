//! Arranges the windows of a tiled workspace so that they share the screen.

mod first_windows;
mod highlight;
mod layout;
mod window;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use tracing::debug;

use crate::config::{matches_executable, TilingSpacing};
use crate::virtual_desktop;
use crate::window_tracking::{enumerate_main_windows, is_window_valid, MainWindowInfo};
use first_windows::FirstWindows;
use highlight::Highlight;
use layout::{fibonacci, is_move, is_side_by_side, resize, Rect, Split};

/// Some programs restore their last position, maximized or not, shortly after opening. A
/// window maximized later was maximized by the user and is left alone.
const OPENING_TIME: Duration = Duration::from_secs(1);

/// How long a window that just appeared counts as part of the current workspace although Windows
/// does not know its workspace yet.
const UNKNOWN_WORKSPACE_TIME: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy)]
struct Tile {
    hwnd: isize,
    since: Instant,
}

/// A window that the user is moving or resizing with the mouse. It is not placed meanwhile.
#[derive(Debug)]
struct Drag {
    hwnd: isize,
    workspace: u128,
    area: Rect,
    /// Windows that share the monitor with it, in layout order.
    windows: Vec<isize>,
    /// As it was before the drag. Everything is computed from here, so Esc undoes it.
    bounds: Rect,
    splits: Vec<Split>,
    /// Once moved it is never a resize, even if Windows then snaps the window to another size.
    moved: bool,
    /// Where the window was at the last step. The mouse only counts at a step: it may go on after
    /// the release, and Windows takes it back after a move with the keyboard.
    last: Rect,
    /// Places the window can go to, on all monitors, and who had them before the drag.
    slots: Vec<Slot>,
    /// Index of its own slot.
    own: usize,
    goal: Goal,
    highlight: Option<Highlight>,
}

/// What happens to a moved window when it is released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goal {
    /// It goes back to its place.
    Stay,
    /// It swaps places with the window of this slot.
    Swap(usize),
    /// This split changes between side by side and stacked.
    Flip(usize),
    /// It stays on a monitor without tiles.
    Leave,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    hwnd: isize,
    /// Work area of its monitor.
    area: Rect,
    place: Rect,
}

impl Drag {
    fn goal_over(&self, slot: usize, cursor: (i32, i32)) -> Goal {
        if slot == self.own {
            return Goal::Stay;
        }
        let index = |slot: usize| {
            let hwnd = self.slots[slot].hwnd;
            self.windows.iter().position(|window| *window == hwnd)
        };
        // Windows of another monitor are in none of the splits of this one.
        let (Some(own), Some(other)) = (index(self.own), index(slot)) else {
            return Goal::Swap(slot);
        };
        // The first of two windows has a split with all the later ones on the other side.
        let split = own.min(other);
        let side_by_side = is_side_by_side(&self.splits, split);
        if is_in_near_half(self.slots[slot].place, cursor, side_by_side, own < other) {
            Goal::Flip(split)
        } else {
            Goal::Swap(slot)
        }
    }
}

#[derive(Debug, Default)]
pub struct Tiler {
    /// Windows of each workspace, in layout order. Minimized ones keep their place.
    workspaces: HashMap<u128, Vec<Tile>>,
    /// Windows that Windows does not let BGWM move.
    refused: HashSet<isize>,
    first_windows: FirstWindows,
    /// When each window appeared. Only recent ones.
    appeared: HashMap<isize, Instant>,
    work_areas: Vec<Rect>,
    spacing: TilingSpacing,
    /// The splits that the user changed in each workspace and monitor.
    splits: HashMap<(u128, Rect), Vec<Split>>,
    drag: Option<Drag>,
}

impl Tiler {
    pub fn tracks(&self, hwnd: isize) -> bool {
        self.workspaces
            .values()
            .flatten()
            .any(|tile| tile.hwnd == hwnd)
    }

    /// For a window that was destroyed. Returns true if it had a place.
    pub fn forget_window(&mut self, hwnd: isize) -> bool {
        self.refused.remove(&hwnd);
        self.appeared.remove(&hwnd);
        self.first_windows.remove(hwnd);
        self.drag.take_if(|drag| drag.hwnd == hwnd);
        let tracked = self.tracks(hwnd);
        for tiles in self.workspaces.values_mut() {
            tiles.retain(|tile| tile.hwnd != hwnd);
        }
        tracked
    }

    /// Takes effect the next time the windows are arranged.
    pub fn set_spacing(&mut self, spacing: TilingSpacing) {
        self.spacing = spacing;
    }

    /// Programs of which only the first window of each process is tiled.
    pub fn set_first_window_only(&mut self, programs: &[String]) {
        if self.first_windows.set_programs(programs) {
            self.find_first_windows(&enumerate_main_windows());
        }
    }

    /// Nothing tells which of the windows already open came first, so the largest of each
    /// process counts as the first.
    fn find_first_windows(&mut self, open: &[MainWindowInfo]) {
        let mut open: Vec<_> = open
            .iter()
            .filter(|info| window::is_resizable(info.hwnd))
            .collect();
        open.sort_by_key(|info| std::cmp::Reverse(window::size(info.hwnd)));
        for info in open {
            self.first_windows
                .add(info.hwnd, info.pid, &info.executable_path);
        }
    }

    /// For a workspace that is no longer tiled. Its windows stay where they are.
    pub fn forget_workspace(&mut self, workspace: u128) {
        self.workspaces.remove(&workspace);
        self.forget_splits(workspace);
    }

    fn forget_splits(&mut self, workspace: u128) {
        self.splits.retain(|(other, _), _| *other != workspace);
    }

    fn tiles(&self, workspace: u128, area: Rect, count: usize) -> Vec<Rect> {
        let splits = self.splits.get(&(workspace, area));
        fibonacci(
            area,
            count,
            self.spacing,
            splits.map_or(&[], |splits| splits),
        )
    }

    /// The user started to move or resize a window of the current workspace.
    pub fn drag_started(&mut self, workspace: u128, hwnd: isize) {
        self.drag = None;
        let tiles = self.workspaces.get(&workspace).map_or(&[][..], |t| t);
        let monitors = by_monitor(tiles);
        let slots: Vec<_> = monitors
            .iter()
            .flat_map(|(area, tiles)| {
                let places = self.tiles(workspace, *area, tiles.len());
                tiles
                    .iter()
                    .zip(places)
                    .map(|(tile, place)| (tile, *area, place))
            })
            .filter(|(tile, ..)| tile.hwnd == hwnd || !is_enlarged_by_user(tile))
            .map(|(tile, area, place)| Slot {
                hwnd: tile.hwnd,
                area,
                place,
            })
            .collect();
        let Some(own) = slots.iter().position(|slot| slot.hwnd == hwnd) else {
            return;
        };
        let Some((area, tiles)) = monitors
            .into_iter()
            .find(|(_, tiles)| tiles.iter().any(|tile| tile.hwnd == hwnd))
        else {
            return;
        };
        let Some(bounds) = window::visible_bounds(hwnd) else {
            return;
        };
        self.drag = Some(Drag {
            hwnd,
            workspace,
            area,
            windows: tiles.iter().map(|tile| tile.hwnd).collect(),
            bounds,
            splits: self
                .splits
                .get(&(workspace, area))
                .cloned()
                .unwrap_or_default(),
            moved: false,
            last: bounds,
            slots,
            own,
            goal: Goal::Stay,
            highlight: None,
        });
    }

    /// The other windows follow the one that is being resized, or make room for the one that is
    /// being moved.
    pub fn dragged(&mut self) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let Some(index) = drag.windows.iter().position(|hwnd| *hwnd == drag.hwnd) else {
            return;
        };
        let Some(bounds) = window::visible_bounds(drag.hwnd) else {
            return;
        };
        drag.moved |= is_move(drag.bounds, bounds);
        let stepped = std::mem::replace(&mut drag.last, bounds) != bounds;
        if drag.moved {
            if stepped {
                self.follow_move();
            }
            return;
        }
        let Some(drag) = &self.drag else {
            return;
        };
        // Windows opened or closed meanwhile change what each edge means.
        let tiles = self.workspaces.get(&drag.workspace).map_or(&[][..], |t| t);
        let same_windows = by_monitor(tiles).iter().any(|(area, tiles)| {
            *area == drag.area && tiles.iter().map(|tile| &tile.hwnd).eq(&drag.windows)
        });
        if !same_windows || window::is_maximized(drag.hwnd) {
            return;
        }

        let mut splits = drag.splits.clone();
        resize(
            drag.area,
            drag.windows.len(),
            self.spacing,
            &mut splits,
            index,
            (drag.bounds, bounds),
        );
        let key = (drag.workspace, drag.area);
        if self.splits.get(&key).map_or(&[][..], |splits| splits) == splits {
            return;
        }
        self.splits.insert(key, splits);

        let targets = self.tiles(drag.workspace, drag.area, drag.windows.len());
        for tile in tiles {
            let index = drag.windows.iter().position(|hwnd| *hwnd == tile.hwnd);
            if let Some(index) = index {
                if tile.hwnd != drag.hwnd && !is_enlarged_by_user(tile) {
                    window::place(tile.hwnd, targets[index]);
                }
            }
        }
    }

    fn follow_move(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        // Back at the start: undone with Esc.
        let goal = if drag.last == drag.bounds {
            Goal::Stay
        } else {
            let Some(cursor) = window::cursor() else {
                return;
            };
            match slot_at(&drag.slots, cursor) {
                Some(slot) => drag.goal_over(slot, cursor),
                // Between two tiles nothing changes.
                None => {
                    let area = window::work_area_at(cursor);
                    let has_tiles = drag.slots.iter().any(|slot| Some(slot.area) == area);
                    if has_tiles {
                        drag.goal
                    } else {
                        Goal::Leave
                    }
                }
            }
        };
        self.set_goal(goal);

        let place = self
            .drag_places()
            .get(self.drag.as_ref().map_or(0, |drag| drag.own))
            .copied();
        let Some(drag) = &mut self.drag else {
            return;
        };
        // A window alone has nowhere else to go.
        if drag.highlight.is_none() && drag.slots.len() > 1 {
            drag.highlight = Highlight::new()
                .inspect_err(|e| debug!("cannot show where the window will go: {e}"))
                .ok();
        }
        if let Some(highlight) = &mut drag.highlight {
            highlight.show(place.filter(|_| goal != Goal::Leave));
        }
    }

    /// Changes the layout as if the window had been released, always from how it was at the start.
    fn set_goal(&mut self, goal: Goal) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let previous = std::mem::replace(&mut drag.goal, goal);
        if previous == goal {
            return;
        }
        if let Some(tiles) = self.workspaces.get_mut(&drag.workspace) {
            for goal in [previous, goal] {
                if let Goal::Swap(slot) = goal {
                    swap(tiles, drag.hwnd, drag.slots[slot].hwnd);
                }
            }
        }
        let mut splits = drag.splits.clone();
        if let Goal::Flip(index) = goal {
            flip(&mut splits, index);
        }
        self.splits.insert((drag.workspace, drag.area), splits);

        let places = self.drag_places();
        if let Some(drag) = &self.drag {
            for (slot, place) in drag.slots.iter().zip(places) {
                if slot.hwnd != drag.hwnd {
                    window::place(slot.hwnd, place);
                }
            }
        }
    }

    /// Where the window of each slot goes with the current goal.
    fn drag_places(&self) -> Vec<Rect> {
        let Some(drag) = &self.drag else {
            return Vec::new();
        };
        let mut places: Vec<_> = drag.slots.iter().map(|slot| slot.place).collect();
        match drag.goal {
            Goal::Stay | Goal::Leave => {}
            Goal::Swap(other) => places.swap(drag.own, other),
            Goal::Flip(_) => {
                let tiles = self.tiles(drag.workspace, drag.area, drag.windows.len());
                for (hwnd, tile) in drag.windows.iter().zip(tiles) {
                    if let Some(slot) = drag.slots.iter().position(|slot| slot.hwnd == *hwnd) {
                        places[slot] = tile;
                    }
                }
            }
        }
        places
    }

    /// A moved window goes to the highlighted slot. Any other goes to its exact place the next time
    /// the windows are arranged.
    pub fn drag_ended(&mut self) {
        self.dragged();
        let places = self.drag_places();
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved || window::is_maximized(drag.hwnd) {
            return;
        }
        if drag.goal != Goal::Leave {
            // Where a window is decides its monitor, so it must be there before arranging.
            window::place(drag.hwnd, places[drag.own]);
        }
    }

    /// Whether a monitor or the taskbar changed since the last call.
    pub fn work_areas_changed(&mut self) -> bool {
        let areas = window::work_areas();
        let changed = areas != self.work_areas;
        self.work_areas = areas;
        changed
    }

    /// Puts a window that is not visible yet where it will go, so that it does not jump there
    /// after appearing. The others only make room once it appears, as it may never do.
    pub fn prepare(&self, workspace: u128, hwnd: isize, pid: u32) {
        if self.tracks(hwnd)
            || self.first_windows.next_floats(pid)
            || self.refused.contains(&hwnd)
            || !window::is_resizable(hwnd)
            || window::is_maximized(hwnd)
        {
            return;
        }
        let Some(area) = window::work_area(hwnd) else {
            return;
        };
        let neighbors = self
            .workspaces
            .get(&workspace)
            .into_iter()
            .flatten()
            .filter(|tile| {
                window::is_shown(tile.hwnd) && window::work_area(tile.hwnd) == Some(area)
            })
            .count();
        if let Some(target) = self.tiles(workspace, area, neighbors + 1).last() {
            window::place(hwnd, *target);
        }
    }

    /// Call for every main window, also in floating workspaces.
    pub fn window_appeared(&mut self, hwnd: isize, pid: u32, executable: &str) {
        self.appeared.insert(hwnd, Instant::now());
        // Splash screens have a fixed size and must not count as the first window.
        if window::is_resizable(hwnd) {
            self.first_windows.add(hwnd, pid, executable);
        }
    }

    /// Puts the windows of the current workspace, which is `workspace`, in their places.
    pub fn arrange(&mut self, workspace: u128) {
        if let Some(drag) = self.drag.as_ref().filter(|drag| drag.moved) {
            // On its way to another monitor it would count as a window of that one.
            if window::is_being_dragged(drag.hwnd) {
                return;
            }
            self.drag_ended();
        }
        self.appeared
            .retain(|_, since| since.elapsed() < UNKNOWN_WORKSPACE_TIME);
        let open = enumerate_main_windows();
        self.find_first_windows(&open);

        let (appeared, first_windows) = (&self.appeared, &self.first_windows);
        let belongs = |hwnd| {
            !first_windows.is_later(hwnd)
                && belongs_to_current_workspace(hwnd, appeared.contains_key(&hwnd))
        };
        let mut tiles = self.workspaces.remove(&workspace).unwrap_or_default();
        update(
            &mut tiles,
            |hwnd| is_window_valid(hwnd) && belongs(hwnd),
            &tileable_windows(open, &self.refused, belongs),
        );

        for ((_, area), splits) in self
            .splits
            .iter_mut()
            .filter(|((other, _), _)| *other == workspace)
        {
            let open = tiles
                .iter()
                .filter(|tile| {
                    window::is_open(tile.hwnd) && window::work_area(tile.hwnd) == Some(*area)
                })
                .count();
            forget_unused_splits(splits, open);
        }

        let dragged = self.drag.as_ref().map(|drag| drag.hwnd);
        loop {
            let mut refused = HashSet::new();
            for (area, tiles) in by_monitor(&tiles) {
                let targets = self.tiles(workspace, area, tiles.len());
                for (tile, target) in tiles.iter().zip(targets) {
                    if dragged != Some(tile.hwnd)
                        && !is_enlarged_by_user(tile)
                        && !window::place(tile.hwnd, target)
                    {
                        refused.insert(tile.hwnd);
                    }
                }
            }
            if refused.is_empty() {
                break;
            }
            // The others share the space of these.
            debug!("windows that cannot be tiled: {refused:?}");
            tiles.retain(|tile| !refused.contains(&tile.hwnd));
            self.refused.extend(refused);
        }
        self.workspaces.insert(workspace, tiles);
    }
}

/// A window that opens after another was closed starts with half of the split.
fn forget_unused_splits(splits: &mut Vec<Split>, windows: usize) {
    splits.truncate(windows.saturating_sub(1));
}

/// Visible windows of each monitor, in layout order, with the work area of the monitor.
fn by_monitor(tiles: &[Tile]) -> Vec<(Rect, Vec<Tile>)> {
    let mut monitors: Vec<(Rect, Vec<Tile>)> = Vec::new();
    for tile in tiles.iter().filter(|tile| window::is_shown(tile.hwnd)) {
        let Some(area) = window::work_area(tile.hwnd) else {
            continue;
        };
        match monitors.iter_mut().find(|(other, _)| *other == area) {
            Some((_, tiles)) => tiles.push(*tile),
            None => monitors.push((area, vec![*tile])),
        }
    }
    monitors
}

/// Maximized or in full screen. The window keeps its place for when it comes back.
fn is_enlarged_by_user(tile: &Tile) -> bool {
    !window::is_resizable(tile.hwnd)
        || (window::is_maximized(tile.hwnd) && tile.since.elapsed() > OPENING_TIME)
}

/// Windows shown on every workspace float, as each workspace has its own layout.
fn belongs_to_current_workspace(hwnd: isize, just_appeared: bool) -> bool {
    virtual_desktop::is_on_current_workspace(hwnd).unwrap_or(just_appeared)
        && !virtual_desktop::is_on_all_workspaces(hwnd)
}

/// Whether the mouse is in the half of `place` that is closer to the dragged window, which comes
/// from the left or from above if it is `before`.
fn is_in_near_half(place: Rect, (x, y): (i32, i32), side_by_side: bool, before: bool) -> bool {
    let (position, start, end) = if side_by_side {
        (x, place.left, place.right)
    } else {
        (y, place.top, place.bottom)
    };
    (position < start + (end - start) / 2) == before
}

fn flip(splits: &mut Vec<Split>, index: usize) {
    if splits.len() <= index {
        splits.resize(index + 1, Split::default());
    }
    splits[index].flipped ^= true;
}

fn slot_at(slots: &[Slot], point: (i32, i32)) -> Option<usize> {
    slots.iter().position(|slot| slot.place.contains(point))
}

fn swap(tiles: &mut [Tile], one: isize, other: isize) {
    let position = |hwnd| tiles.iter().position(|tile| tile.hwnd == hwnd);
    if let (Some(one), Some(other)) = (position(one), position(other)) {
        tiles.swap(one, other);
    }
}

/// Windows that stay keep their order, and new ones go last.
fn update(tiles: &mut Vec<Tile>, stays: impl Fn(isize) -> bool, open: &[isize]) {
    tiles.retain(|tile| stays(tile.hwnd));
    for &hwnd in open {
        if !tiles.iter().any(|tile| tile.hwnd == hwnd) {
            tiles.push(Tile {
                hwnd,
                since: Instant::now(),
            });
        }
    }
}

/// Those of the open windows that can have a tile now, in the same order.
fn tileable_windows(
    open: Vec<MainWindowInfo>,
    refused: &HashSet<isize>,
    belongs: impl Fn(isize) -> bool,
) -> Vec<isize> {
    open.into_iter()
        .filter(|info| {
            !refused.contains(&info.hwnd)
                && window::is_resizable(info.hwnd)
                && window::is_shown(info.hwnd)
                // The settings window is a separate process.
                && !is_bgwm(&info.executable_path)
                && belongs(info.hwnd)
        })
        .map(|info| info.hwnd)
        .collect()
}

/// Whether the program is BGWM itself.
pub fn is_bgwm(executable: &str) -> bool {
    std::env::current_exe()
        .is_ok_and(|bgwm| matches_executable(&bgwm.to_string_lossy(), executable))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(tiles: &[Tile]) -> Vec<isize> {
        tiles.iter().map(|tile| tile.hwnd).collect()
    }

    #[test]
    fn new_windows_go_last_whatever_was_used_last() {
        let mut tiles = Vec::new();
        update(&mut tiles, |_| true, &[1, 2]);
        update(&mut tiles, |_| true, &[3, 2, 1]);
        assert_eq!(order(&tiles), [1, 2, 3]);
    }

    #[test]
    fn closed_window_leaves_and_minimized_one_keeps_its_place() {
        let mut tiles = Vec::new();
        update(&mut tiles, |_| true, &[1, 2, 3]);
        // 1 is minimized: it is not among the open ones, but still belongs here.
        update(&mut tiles, |hwnd| hwnd != 2, &[3]);
        assert_eq!(order(&tiles), [1, 3]);
    }

    #[test]
    fn slot_under_the_mouse() {
        let rect = |left, right| Rect {
            left,
            top: 0,
            right,
            bottom: 100,
        };
        let slots = [(1, rect(0, 100)), (2, rect(110, 200))].map(|(hwnd, place)| Slot {
            hwnd,
            area: rect(0, 200),
            place,
        });
        let at = |x| slot_at(&slots, (x, 50));
        assert_eq!([at(99), at(105), at(110)], [Some(0), None, Some(1)]);
    }

    #[test]
    fn near_half_flips_and_far_half_swaps() {
        let side = |left, right| Rect {
            left,
            top: 0,
            right,
            bottom: 100,
        };
        let slots = [(1, side(0, 100)), (2, side(100, 200))].map(|(hwnd, place)| Slot {
            hwnd,
            area: side(0, 200),
            place,
        });
        let drag = |own: usize| Drag {
            hwnd: slots[own].hwnd,
            workspace: 1,
            area: side(0, 200),
            windows: vec![1, 2],
            bounds: slots[own].place,
            splits: Vec::new(),
            moved: true,
            last: slots[own].place,
            slots: slots.to_vec(),
            own,
            goal: Goal::Stay,
            highlight: None,
        };
        let goals = |own, slot, x: [i32; 2]| x.map(|x| drag(own).goal_over(slot, (x, 50)));
        assert_eq!(goals(0, 1, [140, 160]), [Goal::Flip(0), Goal::Swap(1)]);
        assert_eq!(goals(1, 0, [60, 40]), [Goal::Flip(0), Goal::Swap(0)]);
        assert_eq!(goals(0, 0, [10, 90]), [Goal::Stay; 2]);

        let mut stacked = drag(0);
        flip(&mut stacked.splits, 0);
        // Now only the height counts.
        assert_eq!(stacked.goal_over(1, (190, 10)), Goal::Flip(0));
        assert_eq!(stacked.goal_over(1, (110, 90)), Goal::Swap(1));
    }

    #[test]
    fn swapping_changes_only_those_two() {
        let mut tiles = Vec::new();
        update(&mut tiles, |_| true, &[1, 2, 3]);
        swap(&mut tiles, 1, 3);
        assert_eq!(order(&tiles), [3, 2, 1]);
        swap(&mut tiles, 1, 9);
        assert_eq!(order(&tiles), [3, 2, 1]);
    }

    #[test]
    fn closing_a_window_forgets_only_the_last_split() {
        let [first, second] = [0.7, 0.3].map(|share| Split {
            share,
            ..Split::default()
        });
        let mut splits = vec![first, second];
        forget_unused_splits(&mut splits, 3);
        assert_eq!(splits, [first, second]);
        forget_unused_splits(&mut splits, 2);
        assert_eq!(splits, [first]);
        forget_unused_splits(&mut splits, 1);
        assert!(splits.is_empty());
        forget_unused_splits(&mut splits, 0);
    }

    #[test]
    fn destroyed_window_is_forgotten() {
        let mut tiler = Tiler::default();
        update(tiler.workspaces.entry(7).or_default(), |_| true, &[1, 2]);
        tiler.refused.insert(3);
        assert!(tiler.forget_window(1));
        assert!(!tiler.forget_window(3));
        assert!(!tiler.tracks(1) && tiler.tracks(2));
        assert!(tiler.refused.is_empty());
    }
}
