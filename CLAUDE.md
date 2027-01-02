# Tern

A macOS desktop HTTP client for OpenCollection YAML collections (Bruno 3.1 and later). Portfolio project. The full plan is in `PLAN.md`.

## Stack

- Rust (edition 2024), Cargo workspace.
- `crates/collection`: data model, read and write `.yml` files.
- `crates/engine`: build and send one HTTP request (`reqwest` blocking).
- `crates/script`: run scripts, tests and assertions (`rquickjs`).
- `crates/runner`: run requests with their scripts and tests. `app` and `cli` use it.
- `crates/convert`: conversion of `.bru` folders, import of OpenCollection, Postman, Insomnia, OpenAPI and WSDL files, and export to Postman, with the converters of Bruno in `rquickjs`.
- `crates/cli`: the `tern` command.
- `crates/app`: egui desktop application (`eframe` 0.38).

## Commands

- Run: `cargo run -p app`
- Run a collection in the terminal: `cargo run -p cli -- run examples/demo --env httpbin`
- Check (same as CI): `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all`
- Compare with the Bruno CLI (needs Node.js): `cargo build -p cli && uv run --no-project parity/compare.py`. Its test: `uv run --no-project parity/test_compare.py`
- Coverage: `cargo llvm-cov --summary-only` (keep 100%)

## Rules

- Follow `PLAN.md`. Scope changes go into `PLAN.md` first.
- Use TDD. Write the test first.
- No comments in code.
- Use YAML through `serde-saphyr`. Do not use `serde_yaml` or `serde_yml`.
- Keep unknown fields on save.
- eframe 0.38 uses `App::ui(&mut self, ui, frame)` and `Panel::show(ui, ...)`. Older examples with `update(ctx, ...)` do not compile.
- Add a dependency only in the crate that uses it, and only when the code uses it.

## Git

- Git flow. `develop` is the merge branch.
- Start each `feature/*` branch from `develop`.
- Commit messages: Conventional Commits, `<type>(<scope>): <summary>`.
