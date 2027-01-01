//! Arranges the windows of a tiled workspace so that they share the screen.

mod first_windows;
mod layout;
mod window;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use tracing::debug;

use crate::config::{matches_executable, TilingSpacing};
use crate::virtual_desktop;
use crate::window_tracking::{enumerate_main_windows, is_window_valid, MainWindowInfo};
use first_windows::FirstWindows;
use layout::{fibonacci, Rect};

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
        if let Some(target) = fibonacci(area, neighbors + 1, self.spacing).last() {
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
        self.appeared
            .retain(|_, since| since.elapsed() < UNKNOWN_WORKSPACE_TIME);
        let open = enumerate_main_windows();
        self.find_first_windows(&open);

        let (appeared, first_windows) = (&self.appeared, &self.first_windows);
        let belongs = |hwnd| {
            !first_windows.is_later(hwnd)
                && belongs_to_current_workspace(hwnd, appeared.contains_key(&hwnd))
        };
        let tiles = self.workspaces.entry(workspace).or_default();
        update(
            tiles,
            |hwnd| is_window_valid(hwnd) && belongs(hwnd),
            &tileable_windows(open, &self.refused, belongs),
        );

        loop {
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

            let mut refused = HashSet::new();
            for (area, tiles) in monitors {
                for (tile, target) in tiles.iter().zip(fibonacci(area, tiles.len(), self.spacing)) {
                    if !is_enlarged_by_user(tile) && !window::place(tile.hwnd, target) {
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
    }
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
