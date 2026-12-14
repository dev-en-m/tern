# Tern

A macOS desktop HTTP client for OpenCollection YAML collections (Bruno 3.1 and later). Portfolio project. The full plan is in `PLAN.md`.

## Stack

- Rust (edition 2024), Cargo workspace.
- `crates/collection`: data model, read and write `.yml` files.
- `crates/engine`: build and send one HTTP request (`reqwest` blocking).
- `crates/app`: egui desktop application (`eframe` 0.38).

## Commands

- Run: `cargo run -p app`
- Check (same as CI): `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all`
- Coverage: `cargo llvm-cov --summary-only` (keep 100%)

## Rules

- Follow `PLAN.md`. Scope changes go into `PLAN.md` first.
- Use TDD. Write the test first.
- No comments in code.
- Use YAML through `serde-saphyr`. Do not use `serde_yaml` or `serde_yml`.
- Keep unknown fields on save (`PLAN.md` section 4.4).
- eframe 0.38 uses `App::ui(&mut self, ui, frame)` and `Panel::show(ui, ...)`. Older examples with `update(ctx, ...)` do not compile.
- Add a dependency only in the crate that uses it, and only when the code uses it.

## Git

- Git flow (`PLAN.md` section 7.1). `develop` is the merge branch.
- Start each `feature/*` branch from `develop`.
- Commit messages: Conventional Commits, `<type>(<scope>): <summary>`.
