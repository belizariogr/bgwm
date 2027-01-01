# .github/ — Release workflow

## Purpose

`workflows/release.yml` builds the installer and publishes the GitHub release.

## Ownership

- Owns: the release workflow.
- Does not own: the installer (`installer/`), update checks (`src/updater/`).

## Local Contracts

- A push to `main` publishes `v<version>` if that tag does not exist. The version is the one in
  `Cargo.toml`, so bumping it and merging is the release.

## Decisions

- **No workflow for checks.** It was removed; fmt, clippy and tests run locally before merging.

## Work Guidance

- Bump the version only when the user asks for a release.

## Verification

- The Actions page after a version bump.

## Child DOX Index

_(none)_
