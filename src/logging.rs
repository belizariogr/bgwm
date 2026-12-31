//! Log file: `%USERPROFILE%\.config\bgwm\bgwm.log`.
//!
//! Lines are written by a separate thread, so logging never delays the keyboard hook.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, Sender};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::EnvFilter;
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::config;

/// When reached, the file is renamed to `.old` and a new one is started.
const MAX_SIZE: u64 = 5 * 1024 * 1024;

pub fn log_path() -> PathBuf {
    config::config_dir().join("bgwm.log")
}

/// `RUST_LOG` overrides the default level.
pub fn init() {
    let (lines, receiver) = crossbeam_channel::unbounded();
    let path = log_path();
    let spawned = std::thread::Builder::new()
        .name("log".into())
        .spawn(move || write_lines(&path, &receiver));
    if let Err(e) = spawned {
        eprintln!("failed to start the log thread: {e}");
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("bgwm=debug")),
        )
        .with_ansi(false)
        .with_timer(LocalTime)
        .with_writer(move || LineSender(lines.clone()))
        .try_init();
}

fn write_lines(path: &Path, lines: &Receiver<Vec<u8>>) {
    let mut open: Option<(File, u64)> = None;
    while let Ok(line) = lines.recv() {
        let _ = io::stderr().write_all(&line);
        if open.as_ref().is_some_and(|(_, size)| *size >= MAX_SIZE) {
            open = None;
        }
        if open.is_none() {
            open = open_log(path).ok();
        }
        if let Some((file, size)) = &mut open {
            if file.write_all(&line).is_ok() {
                *size += line.len() as u64;
            } else {
                open = None;
            }
        }
    }
}

fn open_log(path: &Path) -> io::Result<(File, u64)> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(path).is_ok_and(|meta| meta.len() >= MAX_SIZE) {
        fs::rename(path, path.with_extension("log.old"))?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let size = file.metadata()?.len();
    Ok((file, size))
}

/// `tracing` writes one complete line per call.
struct LineSender(Sender<Vec<u8>>);

impl Write for LineSender {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let _ = self.0.send(line.to_vec());
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct LocalTime;

impl FormatTime for LocalTime {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        // SAFETY: no preconditions.
        let t = unsafe { GetLocalTime() };
        write!(
            w,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_log_is_rotated() {
        let dir = std::env::temp_dir().join(format!("bgwm-log-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bgwm.log");
        File::create(&path).unwrap().set_len(MAX_SIZE).unwrap();

        let (_, size) = open_log(&path).unwrap();
        assert_eq!(size, 0);
        assert!(dir.join("bgwm.log.old").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
