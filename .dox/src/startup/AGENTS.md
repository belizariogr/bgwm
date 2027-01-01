# src/startup/ — Starting with Windows

## Purpose

Opens BGWM at sign-in, as administrator.

## Ownership

- `mod.rs`: the `Run` registry key. `admin.rs`: the scheduled task and the handover to it.

## Local Contracts

- The task and the `Run` key never exist together.
- Task name: `BGWM`. The installer depends on it.
- An instance started by the task never runs the task again (`--from-admin-task`).

## Decisions

- **A scheduled task, because only an elevated BGWM can block every hotkey.** Windows hides the
  keyboard from normal programs while an elevated window is focused. A task starts elevated with
  one permission request instead of one at every sign-in.
- **Other ways of opening BGWM run the task and exit**, so there is one instance, with the right
  privileges, that setup can close without being elevated.
- **The task has no time limit, runs on battery and has normal priority.** The defaults stop it
  after 3 days and delay the keyboard hook.
- **Without permission, BGWM still starts**, through the `Run` key and not elevated.

## Work Guidance

## Verification

- `cargo test startup`; `docs/testing.md`, the administrator items.

## Child DOX Index

_(none)_
