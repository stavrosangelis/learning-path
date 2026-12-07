# Codebase guide

Where things live and how to read them. Start here if you are new to the project or to Rust.

> Keep this file current: when a module, folder or major file is added, moved or removed, update the map below in the same change.

## What the app does

A web service that builds a learning path toward a goal: **skill profile → gap analysis → learning path → progress check**, with an LLM agent feature that falls back to deterministic logic when the model is slow, wrong or unavailable. The brief is in [CHALLENGE.md](CHALLENGE.md); design decisions are in [../.worklog/README.md](../.worklog/README.md).

## Map

✅ exists · ⏳ planned (with the step that adds it)

```
src/
  lib.rs              ✅ library root: declares the modules; all logic lives under it
  main.rs             ✅ startup only: config → database → server (or `seed-demo`)
  demo.rs             ✅ demo profiles for a new database, added through the store
  domain/             ✅ pure logic, no database or network; start reading here
    level.rs          ✅ Level enum (None < Beginner < Intermediate < Advanced)
    skill.rs          ✅ SkillId, Skill; IDs ≥ 100000 are custom skills
    graph.rs          ✅ SkillGraph: validation, lookups, checks for new custom skills
    gap.rs            ✅ gap analysis: goal vs current levels → missing skills, with parents; shared skills' levels
    path.rs           ✅ orders missing skills into a path, parents first
    profile.rs        ✅ ProfileId, GoalId, Goal, SavedGoal, ProfileDetails (validated), Profile
    progress.rs       ✅ step status, what's next, replan (done steps survive) and its changes
    preset.rs         ✅ preset goals from data/presets.json, checked against the taxonomy; which one a goal matches
  store/              ✅ SQLite via sqlx; migrations run on connect
    mod.rs            ✅ Store (connect, in-memory for tests), StoreError
    profiles.rs       ✅ create, read, list, update, delete profiles
    goals.rs          ✅ a profile's goals: add, reword, delete, select; skills its other goals share
    skills.rs         ✅ seeding, custom skills (add, edit, remove everywhere), loading the graph; levels, a goal's skills and removed skills
    path.rs           ✅ a goal's saved path; marking a step done or undoing it (in every goal that has it), with the level
    suggestions.rs    ✅ a goal's open suggestion; accepting it (new skills + goal skills)
    settings.rs       ✅ app settings: the LLM provider picked on the settings page
  web/                ✅ HTTP: routes, handlers, the app error type; HTTP tests at the bottom of each file
    mod.rs            ✅ router (all routes + /static), render helpers, trailing-slash redirect, test helpers
    error.rs          ✅ AppError → HTTP response (404, 500; details logged, not shown)
    profiles.rs       ✅ profile list, create, edit, delete; the profile page for the selected goal; form validation
    goals.rs          ✅ goals on the edit page (add, reword, delete); picking the goal the profile page shows
    skills.rs         ✅ skill levels, goal skills and custom skills on the profile page
    custom_skills.rs  ✅ /skills page: add, rename, move and remove custom skills
    path.rs           ✅ learning path card: saved steps, changes preview and apply, done/undo, remove/restore; Markdown export
    agent.rs          ✅ suggest (AI, else the fallback), accept, dismiss; the suggestion on the profile page
    settings.rs       ✅ settings page: pick the LLM provider from llm.toml
  llm/                ✅ the LLM: trait, errors, the provider in use
    config.rs         ✅ Providers: the list in llm.toml (never logs or shows its contents), selection
    openai.rs         ✅ OpenAI-compatible client (Ollama, LM Studio): async-openai's chat types, our timeout and errors
    resilient.rs      ✅ wraps any client: one retry on 429/5xx, a 60 s pause after 3 failures in a row
  agent/              ✅ the agent feature: goal text → suggested goal skills
    mod.rs            ✅ suggest(): prompt, LLM call, fallback on any failure; MAX_* limits
    reply.rs          ✅ reads the LLM's JSON and keeps only what fits the skill graph
    fallback.rs       ✅ deterministic: skill names found in the goal text
migrations/           ✅ database schema as numbered .sql files (never edit one that has run)
templates/            ✅ HTML pages (askama, Jinja-like syntax) styled with Tailwind + daisyUI classes; base.html is the layout; path.md is the Markdown export
static/               ✅ served as-is: app.css (generated, committed) and htmx.min.js (htmx 2.0.11, saved locally so the app works offline)
styles/               ✅ app.css, the Tailwind source of static/app.css; daisyui.mjs (daisyUI 5.8.3 plugin)
scripts/css.sh        ✅ builds static/app.css with the Tailwind standalone CLI (no Node); --watch, --check
scripts/scrub-logs.py ✅ copies agent session logs without personal details, then checks the copies
.worklog/sessions/    ✅ the agent's session logs, scrubbed
data/skills.json      ✅ the skill taxonomy (id, name, parent_id; max depth 2); seeds the skills table at startup
data/presets.json     ✅ preset goals: kind, goal text, built-in skills with levels
llm.example.toml      ✅ LLM settings template; copy to llm.toml (gitignored)
docs/                 ✅ the brief, stack tiers, the plan (PLAN.md), this guide
.worklog/README.md    ✅ decision log (D1, D2, …)
```

| Looking for… | Go to |
|---|---|
| Business rules | `src/domain/` |
| Database schema | `migrations/*.sql` (plain SQL) |
| Database queries | `src/store/` |
| URLs and request handling | `src/web/` |
| Pages and markup | `templates/` |
| Styling | classes in `templates/`, theme in `styles/app.css`; then `scripts/css.sh` |
| LLM prompts, checks and fallback | `src/agent/` |
| LLM client and config | `src/llm/` |
| LLM settings | `llm.example.toml` |
| Why something was built this way | `.worklog/README.md` |
| What's done and what's next | `docs/PLAN.md` |

## Project files

| File | What it is | JS/PHP equivalent |
|---|---|---|
| `Cargo.toml` | Settings, dependencies, lint rules | `package.json` / `composer.json` |
| `Cargo.lock` | Exact dependency versions; never edit by hand | `package-lock.json` |
| `rust-toolchain.toml` | Fixes the Rust version for every machine | `.nvmrc` |
| `rustfmt.toml`, `clippy.toml` | Formatter and linter settings | `.prettierrc`, `.eslintrc` |
| `target/` | Build output (gitignored) | `dist/` |
| `bin/` | Tailwind CLI, downloaded by `scripts/css.sh` (gitignored) | `node_modules/.bin` |
| `.claude/` | Coding agent settings and hooks (format on edit, commit gate including the CSS check) | — |
| `.github/workflows/ci.yml` | CI: fmt, clippy, tests | — |

## Reading Rust here

**Modules are files.** `pub mod domain;` in `lib.rs` loads `src/domain/mod.rs`, which says `pub mod graph;` and so loads `src/domain/graph.rs`. To find something, follow the `mod` lines from `lib.rs`. Items are private unless marked `pub`.

**Unit tests sit at the bottom of each file**, in `#[cfg(test)] mod tests { … }`, compiled only by `cargo test`. HTTP tests too: they need crate-private helpers, so they live in `src/web/` rather than `tests/`.

| Syntax | Meaning |
|---|---|
| `Result<T, E>` | Either a value `T` or an error `E`. Errors are values, not exceptions. |
| `?` | If this is an error, return it now; otherwise take the value. |
| `Option<T>` | A value or nothing; there is no `null`. |
| `&self` / `&mut self` | A method that reads / changes the object. |
| `#[derive(Debug, Clone, …)]` | Generates standard behaviour (printing, copying, comparing). |
| `#[must_use]` | Warns if the caller ignores the return value. |
| `impl Iterator<Item = &T>` | A lazy sequence, like a JS generator. |
| `thiserror::Error` | Derives an error type with a message per variant. |

## Commands

```
cargo run                                  # start the service
cargo test                                 # all tests
cargo clippy --all-targets -- -D warnings  # lints
cargo fmt --all                            # format
scripts/css.sh                             # rebuild static/app.css after changing templates or styles
scripts/css.sh --watch                     # … continuously, beside cargo run
```
