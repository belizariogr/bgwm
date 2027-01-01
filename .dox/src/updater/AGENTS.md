# src/updater/ — Automatic updates

## Purpose

Finds a newer GitHub release, asks the user, and starts its installer.

## Ownership

- `mod.rs`: check, prompt, download, launch, `update_state.json`. `http.rs`: HTTPS GET.

## Local Contracts

- Release asset: `bgwm-setup-<version>.exe`, named by `installer/bgwm.iss`.
- Nothing is installed without the user accepting.
- A declined version is not offered again, and prompts are at least two days apart. "Check for
  updates now" ignores both.

## Decisions

- **WinHTTP instead of an HTTP crate**: no extra dependencies, and it uses the certificates and
  proxy of Windows.
- **The installer leaves BGWM's job object**, or it would die with BGWM in the middle of the update.
- **The setting is read at every hourly check**, so turning it off needs no restart.

## Work Guidance

## Verification

- `cargo test updater`

## Child DOX Index

_(none)_
