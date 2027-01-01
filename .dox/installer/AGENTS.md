# installer/ — Windows installer

## Purpose

Builds `dist/bgwm-setup-<version>.exe` with Inno Setup 6.

## Ownership

- `bgwm.iss`: the setup. `build-installer.ps1`: local build (`run.bat installer`).

## Local Contracts

- Needs the release build of `bgwm.exe` and `bgwm_explorer_hook.dll`.
- The uninstaller gives Explorer's keys back, deletes the administrator task and removes the
  startup entry. User settings stay.

## Decisions

- **Installs per user, without administrator rights**, so updates need no permission. An elevated
  BGWM is closed by ending its task.
- **BGWM is closed by image name, never by process tree**: a setup started by the updater is its
  child and would close itself.
- **Silent updates always open BGWM again.**
- **`ChangesAssociations` is on**, to make Explorer drop the cached icon of the old version.

## Work Guidance

## Verification

- Build the installer and run install, update and uninstall by hand.

## Child DOX Index

_(none)_
