#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use bgwm::startup::admin;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|arg| arg == name);

    // Run by the uninstaller.
    if has("--release-hotkeys") {
        return exit_on_error(bgwm::hotkeys::release_explorer_keys());
    }
    if has(admin::REMOVE_ARG) {
        return exit_on_error(admin::remove_task());
    }
    if has(admin::INSTALL_ARG) {
        let user = args.last().map(String::as_str).unwrap_or_default();
        return exit_on_error(admin::install_task(user));
    }
    if has("--settings") {
        return exit_on_error(bgwm::settings::run_standalone());
    }

    let from_task = has(admin::FROM_TASK_ARG);
    if !from_task && bgwm::config::load().is_ok_and(|config| admin::hand_over(&config.startup)) {
        return;
    }

    // The normal process that ran the task may still be closing.
    let acquired = if from_task {
        bgwm::SingleInstance::acquire_within(std::time::Duration::from_secs(5))
    } else {
        bgwm::SingleInstance::acquire()
    };
    let _single_instance = match acquired {
        Err(bgwm::SingleInstanceError::AlreadyRunning) => return,
        Err(e) => return exit_on_error(Err::<(), _>(e)),
        Ok(guard) => guard,
    };
    exit_on_error(bgwm::run());
}

fn exit_on_error<E: std::fmt::Display>(result: Result<(), E>) {
    if let Err(e) = result {
        eprintln!("BGWM failed: {e}");
        std::process::exit(1);
    }
}
