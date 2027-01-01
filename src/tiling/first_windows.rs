//! Programs of which only the first window of each process is tiled, such as a messenger that opens a small
//! window for calls. Pure bookkeeping.

use std::collections::{HashMap, HashSet};

use crate::config::matches_executable;

#[derive(Debug, Default)]
pub struct FirstWindows {
    /// Executables chosen by the user.
    programs: Vec<String>,
    /// First window of each process. It stays the first while hidden or minimized.
    first: HashMap<u32, isize>,
    /// The later ones. They float until closed, even if the first is closed before.
    later: HashSet<isize>,
}

impl FirstWindows {
    /// Returns true if the list changed. What is known about the windows is then lost.
    pub fn set_programs(&mut self, programs: &[String]) -> bool {
        if self.programs == programs {
            return false;
        }
        *self = Self {
            programs: programs.to_vec(),
            ..Self::default()
        };
        true
    }

    /// Call for windows in the order they appeared. Repeating it changes nothing.
    pub fn add(&mut self, hwnd: isize, pid: u32, executable: &str) {
        if self.is_listed(executable)
            && !self.later.contains(&hwnd)
            && *self.first.entry(pid).or_insert(hwnd) != hwnd
        {
            self.later.insert(hwnd);
        }
    }

    pub fn remove(&mut self, hwnd: isize) {
        self.later.remove(&hwnd);
        self.first.retain(|_, first| *first != hwnd);
    }

    pub fn is_later(&self, hwnd: isize) -> bool {
        self.later.contains(&hwnd)
    }

    /// Whether a window that is about to appear will float.
    pub fn next_floats(&self, pid: u32) -> bool {
        self.first.contains_key(&pid)
    }

    fn is_listed(&self, executable: &str) -> bool {
        self.programs
            .iter()
            .any(|program| matches_executable(program, executable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = r"C:\Apps\Chat_1.2\Chat.exe";

    fn chat_only() -> FirstWindows {
        let mut windows = FirstWindows::default();
        assert!(windows.set_programs(&["chat.exe".into()]));
        windows
    }

    #[test]
    fn only_later_windows_of_listed_programs_float() {
        let mut windows = chat_only();
        assert!(!windows.next_floats(10));
        windows.add(1, 10, CHAT);
        assert!(windows.next_floats(10));
        for (hwnd, executable) in [(2, CHAT), (1, CHAT)] {
            windows.add(hwnd, 10, executable);
        }
        for hwnd in [3, 4] {
            windows.add(hwnd, 20, r"C:\other.exe");
        }
        let floating: Vec<_> = (1..=4).filter(|hwnd| windows.is_later(*hwnd)).collect();
        assert_eq!(floating, [2]);
    }

    #[test]
    fn each_process_has_its_own_first_window() {
        let mut windows = chat_only();
        windows.add(1, 10, CHAT);
        assert!(!windows.next_floats(11));
        windows.add(2, 11, CHAT);
        windows.add(3, 11, CHAT);
        let floating: Vec<_> = (1..=3).filter(|hwnd| windows.is_later(*hwnd)).collect();
        assert_eq!(floating, [3]);
    }

    #[test]
    fn later_window_keeps_floating_after_the_first_closes() {
        let mut windows = chat_only();
        windows.add(1, 10, CHAT);
        windows.add(2, 10, CHAT);
        windows.remove(1);
        windows.add(2, 10, CHAT);
        assert!(windows.is_later(2));
        // The program opens its main window again.
        windows.add(3, 10, CHAT);
        assert!(!windows.is_later(3));
    }

    #[test]
    fn the_same_list_keeps_what_is_known() {
        let mut windows = chat_only();
        windows.add(1, 10, CHAT);
        assert!(!windows.set_programs(&["chat.exe".into()]));
        assert!(windows.next_floats(10));
        assert!(windows.set_programs(&[]));
        assert!(!windows.next_floats(10));
    }
}
