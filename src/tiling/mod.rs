//! Arranges the windows of a tiled workspace so that they share the screen.

mod layout;
mod window;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::debug;

use crate::config::matches_executable;
use crate::virtual_desktop;
use crate::window_tracking::{enumerate_main_windows, is_window_valid};
use layout::{fibonacci, Rect};

/// Some programs restore their last position, maximized or not, shortly after opening. A
/// window maximized later was maximized by the user and is left alone.
const OPENING_TIME: Duration = Duration::from_secs(1);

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
    work_areas: Vec<Rect>,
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
        let tracked = self.tracks(hwnd);
        for tiles in self.workspaces.values_mut() {
            tiles.retain(|tile| tile.hwnd != hwnd);
        }
        tracked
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

    /// Puts the windows of the current workspace, which is `workspace`, in their places.
    pub fn arrange(&mut self, workspace: u128) {
        let tiles = self.workspaces.entry(workspace).or_default();
        update(
            tiles,
            |hwnd| is_window_valid(hwnd) && belongs_to_current_workspace(hwnd),
            &tileable_windows(&self.refused),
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
                for (tile, target) in tiles.iter().zip(fibonacci(area, tiles.len())) {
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
fn belongs_to_current_workspace(hwnd: isize) -> bool {
    virtual_desktop::is_on_current_workspace(hwnd) && !virtual_desktop::is_on_all_workspaces(hwnd)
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

/// Windows of the current workspace that can have a tile, the last used first.
fn tileable_windows(refused: &HashSet<isize>) -> Vec<isize> {
    let bgwm = std::env::current_exe().unwrap_or_else(|_| PathBuf::new());
    enumerate_main_windows()
        .into_iter()
        .filter(|info| {
            !refused.contains(&info.hwnd)
                && window::is_resizable(info.hwnd)
                && window::is_shown(info.hwnd)
                // The settings window is a separate process.
                && !matches_executable(&bgwm.to_string_lossy(), &info.executable_path)
                && belongs_to_current_workspace(info.hwnd)
        })
        .map(|info| info.hwnd)
        .collect()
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
