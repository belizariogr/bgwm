//! Running BGWM as administrator.
//!
//! Windows hides the keyboard from normal programs while an administrator window (often a game)
//! is focused, so hotkeys can only be blocked every time by an elevated BGWM. When BGWM
//! starts with Windows, a scheduled task opens it elevated at sign-in without a UAC prompt.
//! Opening BGWM in another way (shortcut, installer) runs the same task and exits.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

use super::{wide_null, StartupError};
use crate::config::StartupSettings;
use crate::window_tracking::is_process_elevated;

/// Argument of the elevated helper that creates the task; followed by the user it is for.
pub const INSTALL_ARG: &str = "--install-admin-task";
/// Argument of the elevated helper that deletes the task.
pub const REMOVE_ARG: &str = "--remove-admin-task";
/// Passed by the task, so that a start through it never runs the task again.
pub const FROM_TASK_ARG: &str = "--from-admin-task";

const TASK_NAME: &str = "BGWM";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether the task exists and opens this copy of BGWM.
pub fn is_enabled(settings: &StartupSettings) -> bool {
    is_configured(settings) && task_exists()
}

fn is_configured(settings: &StartupSettings) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    settings
        .admin_executable
        .as_deref()
        .is_some_and(|path| path.eq_ignore_ascii_case(&exe.to_string_lossy()))
}

fn task_exists() -> bool {
    schtasks(&["/query", "/tn", TASK_NAME]).is_ok()
}

/// Turns the mode on or off, asking for permission with a UAC prompt.
pub fn set_enabled(settings: &mut StartupSettings, enabled: bool) -> Result<(), StartupError> {
    if enabled {
        let exe = std::env::current_exe()?;
        run_helper(&format!("{INSTALL_ARG} \"{}\"", current_user()))?;
        settings.admin_executable = Some(exe.to_string_lossy().into_owned());
    } else {
        run_helper(REMOVE_ARG)?;
        settings.admin_executable = None;
    }
    Ok(())
}

/// Makes the task open this copy, after an update or a move put BGWM in another folder.
/// Returns true if the settings changed. Only an elevated BGWM can do it.
pub fn follow_executable(settings: &mut StartupSettings) -> Result<bool, StartupError> {
    if !settings.launch_at_login
        || settings.admin_executable.is_none()
        || is_configured(settings)
        || is_process_elevated(std::process::id()) != Some(true)
    {
        return Ok(false);
    }
    let exe = std::env::current_exe()?;
    install_task(&current_user())?;
    settings.admin_executable = Some(exe.to_string_lossy().into_owned());
    Ok(true)
}

/// Opens BGWM through the task if the mode is on. Returns true if the caller must exit to give
/// way to it. An elevated start does it too: setup, without administrator rights, can only close
/// a BGWM that belongs to the task.
pub fn hand_over(settings: &StartupSettings) -> bool {
    is_configured(settings) && schtasks(&["/run", "/tn", TASK_NAME]).is_ok()
}

/// Creates the task. Must run elevated.
pub fn install_task(user: &str) -> Result<(), StartupError> {
    let exe = std::env::current_exe()?;
    let file = task_file();
    let xml: Vec<u8> = std::iter::once(0xFEFF)
        .chain(task_xml(&exe, user).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(&file, xml)?;
    let result = schtasks(&[
        "/create",
        "/f",
        "/tn",
        TASK_NAME,
        "/xml",
        &file.to_string_lossy(),
    ]);
    let _ = std::fs::remove_file(&file);
    result
}

/// Deletes the task. Must run elevated.
pub fn remove_task() -> Result<(), StartupError> {
    if !task_exists() {
        return Ok(());
    }
    schtasks(&["/delete", "/f", "/tn", TASK_NAME])
}

fn task_file() -> PathBuf {
    std::env::temp_dir().join(format!("bgwm-task-{}.xml", std::process::id()))
}

fn current_user() -> String {
    let var = |name| std::env::var(name).unwrap_or_default();
    format!("{}\\{}", var("USERDOMAIN"), var("USERNAME"))
}

/// The defaults of a task would stop BGWM after 3 days or on battery, and give it a low
/// priority, which delays the keyboard hook.
fn task_xml(exe: &Path, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Opens BGWM as administrator when you sign in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author">
    <UserId>{user}</UserId>
    <LogonType>InteractiveToken</LogonType>
    <RunLevel>HighestAvailable</RunLevel>
  </Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec>
    <Command>{exe}</Command>
    <Arguments>{FROM_TASK_ARG}</Arguments>
  </Exec></Actions>
</Task>"#,
        user = escape_xml(user),
        exe = escape_xml(&exe.to_string_lossy()),
    )
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn schtasks(args: &[&str]) -> Result<(), StartupError> {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let output = Command::new(Path::new(&system).join(r"System32\schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(StartupError::Windows(message))
}

/// Runs this program elevated with `args` and waits for it.
fn run_helper(args: &str) -> Result<(), StartupError> {
    let exe = wide_null(&std::env::current_exe()?.to_string_lossy());
    let args = wide_null(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        ..Default::default()
    };
    let mut code = 1;
    // SAFETY: the strings outlive the call, and the returned process handle is closed.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| StartupError::Windows(e.message()))?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let read = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        read.map_err(|e| StartupError::Windows(e.message()))?;
    }
    if code == 0 {
        Ok(())
    } else {
        Err(StartupError::Windows(
            "could not change the administrator task".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_opens_the_program_elevated_without_limits() {
        let xml = task_xml(Path::new(r"C:\A & B\bgwm.exe"), r"PC\me");
        assert!(xml.contains(r"<Command>C:\A &amp; B\bgwm.exe</Command>"));
        assert!(xml.contains(r"<LogonTrigger><UserId>PC\me</UserId></LogonTrigger>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }

    #[test]
    fn only_the_registered_copy_is_configured() {
        let mut settings = StartupSettings::default();
        assert!(!is_configured(&settings));
        settings.admin_executable = Some(r"C:\other\bgwm.exe".into());
        assert!(!is_configured(&settings));
        let exe = std::env::current_exe().unwrap();
        settings.admin_executable = Some(exe.to_string_lossy().to_uppercase());
        assert!(is_configured(&settings));
    }
}
