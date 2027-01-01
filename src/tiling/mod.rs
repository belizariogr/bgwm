//! Arranges the windows of a tiled workspace so that they share the screen.

mod first_windows;
mod front;
mod highlight;
mod layout;
mod window;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use tracing::debug;

use crate::config::{matches_executable, TilingSpacing};
use crate::hotkeys::Edge;
use crate::virtual_desktop;
use crate::window_tracking::{enumerate_main_windows, is_window_valid, MainWindowInfo};
use first_windows::FirstWindows;
use highlight::Highlight;
use layout::{is_move, neighbor, Direction, Layout, Screen};
pub use layout::{Rect, Side};
pub use window::{is_maximized, is_shown, monitor, visible_bounds, work_area};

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

/// How long a window may take to get to the monitor where it was dropped.
const MONITOR_CHANGE_TIME: Duration = Duration::from_secs(1);

/// A window that the user is moving or resizing with the mouse. It is not placed meanwhile.
#[derive(Debug)]
struct Drag {
    hwnd: isize,
    workspace: u128,
    monitor: isize,
    /// As it was before the drag. Everything is computed from here, so Esc undoes it.
    bounds: Rect,
    /// Layouts of the workspace before the drag, by monitor.
    layouts: HashMap<isize, Layout>,
    /// Known from the first step on. Windows may later snap the window to another size or place.
    kind: Option<DragKind>,
    /// Where the window was at the last step. The mouse only counts at a step: it may go on after
    /// the release, and Windows takes it back after a move with the keyboard.
    last: Rect,
    /// Places the window can go to, on all monitors, and who had them before the drag.
    slots: Vec<Slot>,
    goal: Goal,
    highlight: Option<Highlight>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    Resize,
}

/// What happens to a moved window when it is released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goal {
    /// It goes back to its place.
    Stay,
    /// It swaps places with this window.
    Swap(isize),
    /// It takes half of the block of `target`: the left or upper one if `first`.
    Divide {
        target: isize,
        direction: Direction,
        first: bool,
    },
    /// It stays on a monitor without tiles.
    Leave,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    hwnd: isize,
    monitor: isize,
    place: Rect,
}

impl Slot {
    /// What the user asks for with the mouse over this slot. `split` is the direction of the split
    /// between its window and the dragged one, or None if they are on different monitors.
    fn goal(&self, dragged: &Slot, split: Option<Direction>, (x, y): (i32, i32)) -> Goal {
        if self.hwnd == dragged.hwnd {
            return Goal::Stay;
        }
        let place = self.place;
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        let (divides, first) = match split {
            // The lower corner away from the dragged window.
            Some(Direction::SideBySide) => {
                let middle = place.left + width / 2;
                let is_far = if dragged.place.left > place.left {
                    x < middle
                } else {
                    x >= middle
                };
                (is_far && y >= place.bottom - height / 4, false)
            }
            // The two corners away from the dragged window.
            Some(Direction::Stacked) => {
                let is_far = if dragged.place.top > place.top {
                    y < place.top + height / 4
                } else {
                    y >= place.bottom - height / 4
                };
                let corner = width / 4;
                let left = x < place.left + corner;
                (is_far && (left || x >= place.right - corner), left)
            }
            None => (false, false),
        };
        match split {
            Some(direction) if divides => Goal::Divide {
                target: self.hwnd,
                direction: direction.other(),
                first,
            },
            _ => Goal::Swap(self.hwnd),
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
    /// Executables (see `matches_executable`) whose windows float, and those windows.
    floating_programs: Vec<String>,
    floating: HashSet<isize>,
    /// Windows that the user switched, and whether they float. Until they are closed.
    chosen: HashMap<isize, bool>,
    /// Where windows were when the user switched them to tiled.
    floating_bounds: HashMap<isize, Rect>,
    /// When each window appeared. Only recent ones.
    appeared: HashMap<isize, Instant>,
    work_areas: Vec<Rect>,
    spacing: TilingSpacing,
    /// How the windows of each workspace and monitor are placed.
    layouts: HashMap<(u128, isize), Layout>,
    drag: Option<Drag>,
    /// Monitor of windows that were just dropped and may not be there yet.
    dropped: HashMap<isize, (isize, Instant)>,
    /// Where each window was last asked to go.
    requested: HashMap<isize, Rect>,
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
        self.floating.remove(&hwnd);
        self.chosen.remove(&hwnd);
        self.floating_bounds.remove(&hwnd);
        self.dropped.remove(&hwnd);
        self.requested.remove(&hwnd);
        self.drag.take_if(|drag| drag.hwnd == hwnd);
        let tracked = self.tracks(hwnd);
        for tiles in self.workspaces.values_mut() {
            tiles.retain(|tile| tile.hwnd != hwnd);
        }
        tracked
    }

    /// Switches a window of the current workspace between floating and tiled. The others follow the
    /// next time the windows are arranged.
    pub fn toggle_floating(&mut self, workspace: u128, hwnd: isize) {
        if self.drag.as_ref().is_some_and(|drag| drag.hwnd == hwnd) {
            return;
        }
        let is_tiled = self
            .workspaces
            .get(&workspace)
            .is_some_and(|tiles| tiles.iter().any(|tile| tile.hwnd == hwnd));
        if !is_tiled && !window::is_resizable(hwnd) {
            return;
        }
        self.chosen.insert(hwnd, is_tiled);
        if !is_tiled {
            if let Some(bounds) =
                window::visible_bounds(hwnd).filter(|_| !window::is_maximized(hwnd))
            {
                self.floating_bounds.insert(hwnd, bounds);
            }
        } else {
            self.leave_tile(workspace, hwnd);
        }
    }

    /// Moves a tile that starts to float away from its place.
    fn leave_tile(&mut self, workspace: u128, hwnd: isize) {
        if self.is_enlarged(workspace, hwnd) {
            return;
        }
        let Some(screen) = window::work_area(window::monitor(hwnd)) else {
            return;
        };
        let bounds = self
            .floating_bounds
            .get(&hwnd)
            .copied()
            .filter(|bounds| bounds.overlaps(&screen))
            .unwrap_or_else(|| screen.center());
        self.place(hwnd, bounds);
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

    /// Programs whose windows float. Takes effect the next time the windows are arranged.
    pub fn set_floating_programs(&mut self, programs: Vec<String>) {
        if self.floating_programs != programs {
            self.floating_programs = programs;
            self.floating.clear();
        }
    }

    fn is_floating_program(&self, executable: &str) -> bool {
        self.floating_programs
            .iter()
            .any(|program| matches_executable(program, executable))
    }

    /// Unless the user switched the window.
    fn floats_by_default(&self, hwnd: isize) -> bool {
        self.floating.contains(&hwnd) || self.first_windows.is_later(hwnd)
    }

    /// Finds the windows of programs that float. Those that had a tile until now leave it.
    fn find_floating_windows(&mut self, workspace: u128, open: &[MainWindowInfo]) {
        for info in open {
            if !self.is_floating_program(&info.executable_path) || !self.floating.insert(info.hwnd)
            {
                continue;
            }
            let has_tile = self
                .workspaces
                .get(&workspace)
                .is_some_and(|tiles| tiles.iter().any(|tile| tile.hwnd == info.hwnd));
            if has_tile
                && !self.chosen.contains_key(&info.hwnd)
                && belongs_to_current_workspace(info.hwnd, false)
            {
                self.leave_tile(workspace, info.hwnd);
            }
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

    /// For the current workspace when it is not tiled. Its windows stay where they are.
    pub fn forget_workspace(&mut self, workspace: u128) {
        front::restore_current_workspace();
        self.workspaces.remove(&workspace);
        self.layouts.retain(|(other, _), _| *other != workspace);
    }

    /// Monitors of a workspace with their layouts.
    fn monitors(&self, workspace: u128) -> impl Iterator<Item = (isize, &Layout)> {
        self.layouts
            .iter()
            .filter(move |((other, _), _)| *other == workspace)
            .map(|((_, monitor), layout)| (*monitor, layout))
    }

    fn screen(&self, monitor: isize) -> Option<Screen<'static>> {
        Some(Screen {
            area: window::work_area(monitor)?,
            spacing: self.spacing,
            is_shown: &window::is_shown,
        })
    }

    /// Visible windows of a workspace.
    fn slots(&self, workspace: u128) -> Vec<Slot> {
        self.monitors(workspace)
            .filter_map(|(monitor, layout)| Some((monitor, layout.places(&self.screen(monitor)?))))
            .flat_map(|(monitor, places)| {
                places.into_iter().map(move |(hwnd, place)| Slot {
                    hwnd,
                    monitor,
                    place,
                })
            })
            .collect()
    }

    /// Which edges of a window follow the mouse when it is resized from anywhere: of a tile, those
    /// next to another one.
    pub fn edges_to_resize(&self, workspace: u128, hwnd: isize) -> (Edge, Edge) {
        edges_to_resize(&self.slots(workspace), hwnd)
    }

    fn is_enlarged(&self, workspace: u128, hwnd: isize) -> bool {
        self.workspaces
            .get(&workspace)
            .into_iter()
            .flatten()
            .any(|tile| tile.hwnd == hwnd && is_enlarged_by_user(tile))
    }

    /// Returns false if Windows does not let BGWM move it.
    fn place(&mut self, hwnd: isize, place: Rect) -> bool {
        let is_moving = self.requested.insert(hwnd, place) != Some(place);
        window::place(hwnd, place, is_moving)
    }

    /// Returns the windows that Windows does not let BGWM move.
    fn place_windows(&mut self, workspace: u128, dragged: Option<isize>) -> HashSet<isize> {
        let mut slots = self.slots(workspace);
        slots.retain(|slot| dragged != Some(slot.hwnd) && !self.is_enlarged(workspace, slot.hwnd));
        slots.retain(|slot| !self.place(slot.hwnd, slot.place));
        slots.into_iter().map(|slot| slot.hwnd).collect()
    }

    /// Monitor of each window that is not where it belongs yet.
    fn expected_monitors(&mut self) -> HashMap<isize, isize> {
        self.dropped.retain(|hwnd, (monitor, since)| {
            since.elapsed() < MONITOR_CHANGE_TIME && window::monitor(*hwnd) != *monitor
        });
        let dropped = self
            .dropped
            .iter()
            .map(|(hwnd, (monitor, _))| (*hwnd, *monitor));
        // An edge pulled into another monitor does not take the window there.
        let resized = self
            .drag
            .iter()
            .filter(|drag| drag.kind != Some(DragKind::Move))
            .map(|drag| (drag.hwnd, drag.monitor));
        dropped.chain(resized).collect()
    }

    /// Adds new windows to the layout of their monitor and takes out those that left.
    fn update_layouts(&mut self, workspace: u128) {
        let expected = self.expected_monitors();
        let Some(tiles) = self.workspaces.get_mut(&workspace) else {
            return;
        };
        let mut monitors: HashMap<isize, Vec<isize>> = HashMap::new();
        for tile in tiles.iter().filter(|tile| window::is_open(tile.hwnd)) {
            let monitor = expected
                .get(&tile.hwnd)
                .copied()
                .unwrap_or_else(|| window::monitor(tile.hwnd));
            monitors.entry(monitor).or_default().push(tile.hwnd);
        }
        self.layouts
            .retain(|(other, monitor), _| *other != workspace || monitors.contains_key(monitor));
        let mut order = Vec::new();
        for (monitor, windows) in monitors {
            let layout = self.layouts.entry((workspace, monitor)).or_default();
            layout.update(&windows);
            order.extend(layout.windows());
        }
        // If the monitors change, the layouts are made again in this order.
        tiles.sort_by_key(|tile| order.iter().position(|hwnd| *hwnd == tile.hwnd));
    }

    /// The user started to move or resize a window of the current workspace.
    pub fn drag_started(&mut self, workspace: u128, hwnd: isize) {
        self.drag = None;
        let mut slots = self.slots(workspace);
        slots.retain(|slot| slot.hwnd == hwnd || !self.is_enlarged(workspace, slot.hwnd));
        let Some(own) = slots.iter().find(|slot| slot.hwnd == hwnd) else {
            return;
        };
        let Some(bounds) = window::visible_bounds(hwnd) else {
            return;
        };
        self.drag = Some(Drag {
            hwnd,
            workspace,
            monitor: own.monitor,
            bounds,
            layouts: self
                .monitors(workspace)
                .map(|(monitor, layout)| (monitor, layout.clone()))
                .collect(),
            kind: None,
            last: bounds,
            slots,
            goal: Goal::Stay,
            highlight: None,
        });
    }

    /// The other windows follow the one that is being resized, or make room for the one that is
    /// being moved.
    pub fn dragged(&mut self) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        if let Some(bounds) = window::visible_bounds(drag.hwnd) {
            if std::mem::replace(&mut drag.last, bounds) != bounds {
                let kind = if is_move(drag.bounds, bounds) {
                    DragKind::Move
                } else {
                    DragKind::Resize
                };
                match *drag.kind.get_or_insert(kind) {
                    DragKind::Move => self.follow_move(&mut drag),
                    // Otherwise Windows snapped it: the user only moved one of the edges.
                    DragKind::Resize if kind == DragKind::Resize => self.follow_resize(&drag),
                    DragKind::Resize => {}
                }
            }
        }
        self.drag = Some(drag);
    }

    fn follow_resize(&mut self, drag: &Drag) {
        let key = (drag.workspace, drag.monitor);
        let (Some(before), Some(now), Some(screen)) = (
            drag.layouts.get(&drag.monitor),
            self.layouts.get(&key),
            self.screen(drag.monitor),
        ) else {
            return;
        };
        // Windows opened or closed meanwhile change what each edge means.
        if before.windows() != now.windows() || window::is_maximized(drag.hwnd) {
            return;
        }
        let mut layout = before.clone();
        layout.resize(drag.hwnd, (drag.bounds, drag.last), &screen);
        if layout != *now {
            self.layouts.insert(key, layout);
            self.place_windows(drag.workspace, Some(drag.hwnd));
        }
    }

    fn follow_move(&mut self, drag: &mut Drag) {
        // Back at the start: undone with Esc.
        let goal = if drag.last == drag.bounds {
            Goal::Stay
        } else {
            let Some(cursor) = window::cursor() else {
                return;
            };
            self.goal_at(drag, cursor)
        };
        if goal != drag.goal {
            drag.goal = goal;
            self.apply_goal(drag);
        }

        // A window alone has nowhere else to go.
        if drag.highlight.is_none() && drag.slots.len() > 1 {
            drag.highlight = Highlight::new()
                .inspect_err(|e| debug!("cannot show where the window will go: {e}"))
                .ok();
        }
        let place = self.goal_slot(drag).map(|slot| slot.place);
        if let Some(highlight) = &mut drag.highlight {
            highlight.show(place);
        }
    }

    fn goal_at(&self, drag: &Drag, cursor: (i32, i32)) -> Goal {
        let Some(slot) = drag.slots.iter().find(|slot| slot.place.contains(cursor)) else {
            // Between two tiles nothing changes.
            let monitor = window::monitor_at(cursor);
            return if drag.slots.iter().any(|slot| slot.monitor == monitor) {
                drag.goal
            } else {
                Goal::Leave
            };
        };
        let Some(own) = drag.slots.iter().find(|slot| slot.hwnd == drag.hwnd) else {
            return Goal::Stay;
        };
        let split = self.screen(drag.monitor).and_then(|screen| {
            let layout = drag.layouts.get(&drag.monitor)?;
            layout.direction_between(drag.hwnd, slot.hwnd, &screen)
        });
        slot.goal(own, split, cursor)
    }

    /// Where the dragged window goes when released.
    fn goal_slot(&self, drag: &Drag) -> Option<Slot> {
        self.slots(drag.workspace)
            .into_iter()
            .find(|slot| slot.hwnd == drag.hwnd && drag.goal != Goal::Leave)
    }

    /// Changes the layout as if the window had been released, always from how it was at the start.
    fn apply_goal(&mut self, drag: &Drag) {
        let mut layouts = drag.layouts.clone();
        match drag.goal {
            Goal::Stay | Goal::Leave => {}
            Goal::Divide {
                target,
                direction,
                first,
            } => {
                if let Some(layout) = layouts.get_mut(&drag.monitor) {
                    layout.divide(target, drag.hwnd, direction);
                    if first {
                        layout.swap(target, drag.hwnd);
                    }
                }
            }
            Goal::Swap(other) => {
                let screen = self.screen(drag.monitor);
                swap(
                    &mut layouts,
                    drag.hwnd,
                    other,
                    screen.map(|s| (drag.monitor, s)),
                );
            }
        }
        for (monitor, layout) in layouts {
            self.layouts.insert((drag.workspace, monitor), layout);
        }
        self.place_windows(drag.workspace, Some(drag.hwnd));
    }

    /// A moved window goes to the highlighted place. Any other goes to its exact place the next
    /// time the windows are arranged.
    pub fn drag_ended(&mut self) {
        self.dragged();
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.kind.is_none() || window::is_maximized(drag.hwnd) {
            return;
        }
        let Some(slot) = self.goal_slot(&drag) else {
            return;
        };
        // Windows are placed without waiting, and arranging must not find them on the old monitor.
        let now = Instant::now();
        self.dropped.insert(slot.hwnd, (slot.monitor, now));
        if let Goal::Swap(other) = drag.goal {
            self.dropped.insert(other, (drag.monitor, now));
        }
        self.place(slot.hwnd, slot.place);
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
    pub fn prepare(&self, workspace: u128, hwnd: isize, pid: u32, executable: &str) {
        if self.tracks(hwnd)
            || self.first_windows.next_floats(pid)
            || self.is_floating_program(executable)
            || self.refused.contains(&hwnd)
            || !window::is_resizable(hwnd)
            || window::is_maximized(hwnd)
        {
            return;
        }
        let monitor = window::monitor(hwnd);
        let Some(screen) = self.screen(monitor) else {
            return;
        };
        let mut layout = self
            .layouts
            .get(&(workspace, monitor))
            .cloned()
            .unwrap_or_default();
        layout.push(hwnd);
        let places = layout.places(&Screen {
            is_shown: &|other| other == hwnd || window::is_shown(other),
            ..screen
        });
        if let Some((_, place)) = places.into_iter().find(|(other, _)| *other == hwnd) {
            window::place(hwnd, place, false);
        }
    }

    /// The nearest tile on one side of a window, which may be floating.
    pub fn next_to(&self, workspace: u128, hwnd: isize, side: Side) -> Option<isize> {
        let slots = self.slots(workspace);
        let others = || {
            slots
                .iter()
                .filter(|slot| slot.hwnd != hwnd)
                .map(|slot| (slot.hwnd, slot.place))
        };
        if let Some(own) = slots.iter().find(|slot| slot.hwnd == hwnd) {
            return neighbor(own.place, side, others());
        }
        // A floating window covers several tiles, so its middle counts.
        let middle = window::visible_bounds(hwnd)?.middle();
        neighbor(middle, side, others()).or_else(|| {
            others()
                .find(|(_, place)| place.overlaps(&middle))
                .map(|(other, _)| other)
        })
    }

    /// Swaps a tile with the nearest one on that side, which may be on another monitor. Takes effect
    /// the next time the windows are arranged.
    pub fn move_tile(&mut self, workspace: u128, hwnd: isize, side: Side) {
        if self.drag.is_some() {
            return;
        }
        let mut slots = self.slots(workspace);
        slots.retain(|slot| !self.is_enlarged(workspace, slot.hwnd));
        let Some(own) = slots.iter().find(|slot| slot.hwnd == hwnd) else {
            return;
        };
        let others = slots.iter().map(|slot| (slot.hwnd, slot.place));
        let Some(target) = neighbor(own.place, side, others)
            .and_then(|other| slots.iter().find(|slot| slot.hwnd == other))
        else {
            return;
        };
        let mut layouts: HashMap<isize, Layout> = self
            .monitors(workspace)
            .map(|(monitor, layout)| (monitor, layout.clone()))
            .collect();
        let screen = self.screen(own.monitor);
        swap(
            &mut layouts,
            hwnd,
            target.hwnd,
            screen.map(|screen| (own.monitor, screen)),
        );
        for (monitor, layout) in layouts {
            self.layouts.insert((workspace, monitor), layout);
        }
        // Arranging must not find them on the old monitor.
        let now = Instant::now();
        self.dropped.insert(hwnd, (target.monitor, now));
        self.dropped.insert(target.hwnd, (own.monitor, now));
    }

    /// Side by side becomes stacked and the other way around, for a tile and its neighbor.
    pub fn flip_split(&mut self, workspace: u128, hwnd: isize) {
        self.change_layout(workspace, hwnd, |layout, screen| layout.flip(hwnd, screen));
    }

    /// Makes a tile larger or smaller, and its neighbors the opposite.
    pub fn grow(&mut self, workspace: u128, hwnd: isize, larger: bool) {
        self.change_layout(workspace, hwnd, |layout, screen| {
            layout.grow(hwnd, larger, screen);
        });
    }

    /// For the layout of a tile. Takes effect the next time the windows are arranged.
    fn change_layout(
        &mut self,
        workspace: u128,
        hwnd: isize,
        change: impl FnOnce(&mut Layout, &Screen),
    ) {
        if self.drag.is_some() || self.is_enlarged(workspace, hwnd) {
            return;
        }
        let Some(monitor) = self
            .slots(workspace)
            .iter()
            .find(|slot| slot.hwnd == hwnd)
            .map(|slot| slot.monitor)
        else {
            return;
        };
        let screen = self.screen(monitor);
        if let (Some(screen), Some(layout)) = (screen, self.layouts.get_mut(&(workspace, monitor)))
        {
            change(layout, &screen);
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
        if let Some(drag) = self
            .drag
            .as_ref()
            .filter(|drag| drag.kind == Some(DragKind::Move))
        {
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
        self.find_floating_windows(workspace, &open);

        let mut tiles = self.workspaces.remove(&workspace).unwrap_or_default();
        let belongs = |hwnd| {
            let floats = self.chosen.get(&hwnd).copied();
            !floats.unwrap_or_else(|| self.floats_by_default(hwnd))
                && belongs_to_current_workspace(hwnd, self.appeared.contains_key(&hwnd))
        };
        update(
            &mut tiles,
            |hwnd| is_window_valid(hwnd) && belongs(hwnd),
            &tileable_windows(open, &self.refused, belongs),
        );
        self.workspaces.insert(workspace, tiles);

        let dragged = self.drag.as_ref().map(|drag| drag.hwnd);
        loop {
            self.update_layouts(workspace);
            let refused = self.place_windows(workspace, dragged);
            if refused.is_empty() {
                break;
            }
            // The others share the space of these.
            debug!("windows that cannot be tiled: {refused:?}");
            if let Some(tiles) = self.workspaces.get_mut(&workspace) {
                tiles.retain(|tile| !refused.contains(&tile.hwnd));
            }
            self.refused.extend(refused);
        }

        let tiles: Vec<isize> = self
            .workspaces
            .get(&workspace)
            .into_iter()
            .flatten()
            .map(|tile| tile.hwnd)
            .collect();
        front::update(&tiles);
    }
}

fn edges_to_resize(slots: &[Slot], hwnd: isize) -> (Edge, Edge) {
    let Some(own) = slots.iter().find(|slot| slot.hwnd == hwnd) else {
        return (Edge::Far, Edge::Far);
    };
    // The tiles of a monitor always cover all of it together.
    let others = || {
        slots
            .iter()
            .filter(|slot| slot.monitor == own.monitor)
            .map(|slot| slot.place)
    };
    let edge = |is_last: bool, is_first: bool| match (is_last, is_first) {
        (false, _) => Edge::Far,
        (true, false) => Edge::Near,
        (true, true) => Edge::Neither,
    };
    (
        edge(
            others().all(|other| own.place.right >= other.right),
            others().all(|other| own.place.left <= other.left),
        ),
        edge(
            others().all(|other| own.place.bottom >= other.bottom),
            others().all(|other| own.place.top <= other.top),
        ),
    )
}

/// Undoes what would outlive BGWM: floating windows are no longer always in front.
pub fn release_windows() {
    front::restore_all();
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

/// Two windows exchange places. `screen` is the monitor of the first one. If the other is there
/// too they keep their sizes, otherwise each takes the size of its new place.
fn swap(
    layouts: &mut HashMap<isize, Layout>,
    one: isize,
    other: isize,
    screen: Option<(isize, Screen)>,
) {
    let has_swapped = screen.is_some_and(|(monitor, screen)| {
        layouts
            .get_mut(&monitor)
            .is_some_and(|layout| layout.swap_with_sizes(one, other, &screen))
    });
    if has_swapped {
        return;
    }
    for layout in layouts.values_mut() {
        layout.swap(one, other);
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
    fn edges_next_to_another_tile_are_resized() {
        let slot = |hwnd, monitor, left, top, right, bottom| Slot {
            hwnd,
            monitor,
            place: Rect {
                left,
                top,
                right,
                bottom,
            },
        };
        // One at the left, two stacked at the right, and one alone on another monitor.
        let slots = [
            slot(1, 1, 0, 0, 500, 1000),
            slot(2, 1, 500, 0, 1000, 500),
            slot(3, 1, 500, 500, 1000, 1000),
            slot(4, 2, 1000, 0, 3000, 2000),
        ];
        assert_eq!(edges_to_resize(&slots, 1), (Edge::Far, Edge::Neither));
        assert_eq!(edges_to_resize(&slots, 2), (Edge::Near, Edge::Far));
        assert_eq!(edges_to_resize(&slots, 3), (Edge::Near, Edge::Near));
        assert_eq!(edges_to_resize(&slots, 4), (Edge::Neither, Edge::Neither));
        // A floating window.
        assert_eq!(edges_to_resize(&slots, 9), (Edge::Far, Edge::Far));
    }

    fn slot(hwnd: isize, left: i32, top: i32) -> Slot {
        Slot {
            hwnd,
            monitor: 1,
            place: Rect {
                left,
                top,
                right: left + 1000,
                bottom: top + 400,
            },
        }
    }

    #[test]
    fn beside_each_other_the_far_lower_corner_divides() {
        let (left, right) = (slot(1, 0, 0), slot(2, 1000, 0));
        let above = |target| Goal::Divide {
            target,
            direction: Direction::Stacked,
            first: false,
        };
        let goal = |x, y| left.goal(&right, Some(Direction::SideBySide), (x, y));
        assert_eq!([goal(10, 300), goal(499, 390)], [above(1); 2]);
        for (x, y) in [(10, 10), (10, 299), (500, 390), (990, 390)] {
            assert_eq!(goal(x, y), Goal::Swap(1));
        }

        let goal = |x, y| right.goal(&left, Some(Direction::SideBySide), (x, y));
        assert_eq!(goal(1499, 390), Goal::Swap(2));
        assert_eq!(goal(1990, 299), Goal::Swap(2));
        assert_eq!(goal(1500, 300), above(2));

        assert_eq!(left.goal(&right, None, (10, 390)), Goal::Swap(1));
        assert_eq!(left.goal(&left, None, (10, 390)), Goal::Stay);
    }

    #[test]
    fn stacked_the_two_far_corners_divide() {
        let (upper, lower) = (slot(1, 0, 0), slot(2, 0, 400));
        let beside = |target, first| Goal::Divide {
            target,
            direction: Direction::SideBySide,
            first,
        };
        let goal = |x, y| upper.goal(&lower, Some(Direction::Stacked), (x, y));
        assert_eq!([goal(249, 10), goal(249, 99)], [beside(1, true); 2]);
        assert_eq!([goal(750, 10), goal(750, 99)], [beside(1, false); 2]);
        for (x, y) in [(250, 10), (749, 10), (10, 100), (990, 100)] {
            assert_eq!(goal(x, y), Goal::Swap(1));
        }

        let goal = |x, y| lower.goal(&upper, Some(Direction::Stacked), (x, y));
        assert_eq!(goal(10, 410), Goal::Swap(2));
        assert_eq!(goal(500, 790), Goal::Swap(2));
        assert_eq!(goal(10, 700), beside(2, true));
        assert_eq!(goal(990, 700), beside(2, false));
    }

    #[test]
    fn swapping_within_and_between_monitors() {
        let layout = |windows: &[isize]| {
            let mut layout = Layout::default();
            layout.update(windows);
            layout
        };
        let mut layouts = HashMap::from([(1, layout(&[1, 2])), (2, layout(&[3]))]);
        swap(&mut layouts, 1, 2, None);
        assert_eq!(layouts[&1].windows(), [2, 1]);
        swap(&mut layouts, 1, 3, None);
        assert_eq!(layouts[&1].windows(), [2, 3]);
        assert_eq!(layouts[&2].windows(), [1]);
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
