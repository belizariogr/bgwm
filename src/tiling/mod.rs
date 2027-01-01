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
use layout::{fibonacci, is_move, resize, Rect};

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
    shares: Vec<f64>,
    /// Once moved it is never a resize, even if Windows then snaps the window to another size.
    moved: bool,
    /// Where the window was at the last step. The mouse only counts at a step: it may go on after
    /// the release, and Windows takes it back after a move with the keyboard.
    last: Rect,
    /// Places the window can go to, on all monitors, and who had them before the drag.
    slots: Vec<Slot>,
    /// Index of its own slot.
    own: usize,
    /// Slot where it would go now. None on a monitor without tiles, where it just stays.
    target: Option<usize>,
    highlight: Option<Highlight>,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    hwnd: isize,
    /// Work area of its monitor.
    area: Rect,
    place: Rect,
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
    /// How the user divided the splits of each workspace and monitor.
    shares: HashMap<(u128, Rect), Vec<f64>>,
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
        self.forget_shares(workspace);
    }

    fn forget_shares(&mut self, workspace: u128) {
        self.shares.retain(|(other, _), _| *other != workspace);
    }

    fn tiles(&self, workspace: u128, area: Rect, count: usize) -> Vec<Rect> {
        let shares = self.shares.get(&(workspace, area));
        fibonacci(
            area,
            count,
            self.spacing,
            shares.map_or(&[], |shares| shares),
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
            shares: self
                .shares
                .get(&(workspace, area))
                .cloned()
                .unwrap_or_default(),
            moved: false,
            last: bounds,
            slots,
            own,
            target: Some(own),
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

        let mut shares = drag.shares.clone();
        resize(
            drag.area,
            drag.windows.len(),
            self.spacing,
            &mut shares,
            index,
            (drag.bounds, bounds),
        );
        let key = (drag.workspace, drag.area);
        if self.shares.get(&key).map_or(&[][..], |shares| shares) == shares {
            return;
        }
        self.shares.insert(key, shares);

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
        let Some(drag) = &mut self.drag else {
            return;
        };
        let target = if drag.last == drag.bounds {
            // Undone with Esc.
            Some(drag.own)
        } else {
            let Some(cursor) = window::cursor() else {
                return;
            };
            match slot_at(&drag.slots, cursor) {
                Some(slot) => Some(slot),
                // Between two tiles nothing changes.
                None => {
                    let area = window::work_area_at(cursor);
                    let has_tiles = drag.slots.iter().any(|slot| Some(slot.area) == area);
                    drag.target.filter(|_| has_tiles)
                }
            }
        };

        // A window alone has nowhere else to go.
        if drag.highlight.is_none() && drag.slots.len() > 1 {
            drag.highlight = Highlight::new()
                .inspect_err(|e| debug!("cannot show where the window will go: {e}"))
                .ok();
        }
        if let Some(highlight) = &mut drag.highlight {
            highlight.show(target.map(|target| drag.slots[target].place));
        }
        self.swap_with(target);
    }

    /// The window in the slot `target` goes to the place the dragged one had, and the one that was
    /// there before goes back to its own.
    fn swap_with(&mut self, target: Option<usize>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let previous = std::mem::replace(&mut drag.target, target);
        if previous == target {
            return;
        }
        let Some(tiles) = self.workspaces.get_mut(&drag.workspace) else {
            return;
        };
        let other = |slot: Option<usize>| {
            slot.filter(|slot| *slot != drag.own)
                .map(|slot| drag.slots[slot])
        };
        if let Some(slot) = other(previous) {
            swap(tiles, drag.hwnd, slot.hwnd);
            window::place(slot.hwnd, slot.place);
        }
        if let Some(slot) = other(target) {
            swap(tiles, drag.hwnd, slot.hwnd);
            window::place(slot.hwnd, drag.slots[drag.own].place);
        }
    }

    /// A moved window goes to the highlighted slot. Any other goes to its exact place the next time
    /// the windows are arranged.
    pub fn drag_ended(&mut self) {
        self.dragged();
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved || window::is_maximized(drag.hwnd) {
            return;
        }
        if let Some(target) = drag.target {
            // Where a window is decides its monitor, so it must be there before arranging.
            window::place(drag.hwnd, drag.slots[target].place);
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

        for ((_, area), shares) in self
            .shares
            .iter_mut()
            .filter(|((other, _), _)| *other == workspace)
        {
            let open = tiles
                .iter()
                .filter(|tile| {
                    window::is_open(tile.hwnd) && window::work_area(tile.hwnd) == Some(*area)
                })
                .count();
            forget_unused_splits(shares, open);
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
fn forget_unused_splits(shares: &mut Vec<f64>, windows: usize) {
    shares.truncate(windows.saturating_sub(1));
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
        let mut shares = vec![0.7, 0.3];
        forget_unused_splits(&mut shares, 3);
        assert_eq!(shares, [0.7, 0.3]);
        forget_unused_splits(&mut shares, 2);
        assert_eq!(shares, [0.7]);
        forget_unused_splits(&mut shares, 1);
        assert!(shares.is_empty());
        forget_unused_splits(&mut shares, 0);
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
