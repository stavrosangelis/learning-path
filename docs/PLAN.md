# Plan

The order of work, and where it stands. Steps are a sequence, not a schedule.

> Keep this file current: update a step's status when it starts, goes into review or is committed, and record any change to scope or order.

**Deadline:** Wed 9 Dec 2026, 09:00 CET. Steps 3–5 cover the five core capabilities; if time runs short, cut extensions in step 7 first.

**Every step:** code → human review → tests → commit (code and tests together). Choices that shape the design go into the decision log.

Status: ✅ done · 🔨 in progress · 🔍 in review · ⏳ to do

## Steps

### 1. Scaffold ✅
CLAUDE.md, hooks (format on edit, commit gate), CI, lint rules, pinned toolchain, `llm.example.toml`, decision log D1–D3.

### 2. Domain logic (pure, no I/O)
- **2a. Types and skill graph** ✅: `SkillId`, `Level`, `Skill`, `SkillGraph` (loading, validation, lookups, custom skills from ID 100000 with unique IDs and names). D4.
- **2b. Gap analysis** ✅: goal requirements vs current levels → missing skills; parents of a missing skill pulled in; skills added or removed by hand.
- **2c. Path ordering** ✅: missing skills ordered with parents before children, each family kept together; `proptest` for the ordering invariants.

### 3. Storage and the first pages
- **3a. Storage** ✅: sqlx + SQLite (D5), `migrations/0001_init.sql`, `src/store/`: all skills in one table seeded from `skills.json` (D7); profiles (create, read, list, update, delete), levels, goal skills, removed skills, custom skills. Several profiles, no login (D6).
- **3b. Server and profile pages** ✅: `main.rs` wiring (including seeding skills at startup), app error type, layout, profile list and edit pages (axum, askama, htmx). HTTP tests against in-memory SQLite.
- **3c. Skills on the profile** ✅: current levels and the goal's skills (add, change, remove) with an autocomplete skill picker; custom skills; htmx via `hx-boost` (D8). Restyled with Tailwind + daisyUI (D9): profile summary with a separate edit page, two columns, custom skills folded away.
- **3d. Gap and path** ✅: on the profile page, the missing skills (have → need, and why) and the ordered path, updated as levels and goal skills change; remove a skill from the gap and restore it.

### 4. Progress check ✅
Step status, what comes next, replanning when the goal or profile changes, and a diff showing what changed. Invariant: done steps survive a replan. The path is saved; a fresh plan is compared with it on each load, the changes are shown as a preview and applied with one click (D10). Marking a step done raises the level to the step's level; undo restores it.

### 5. Agent feature ✅
LLM behind a trait; OpenAI-compatible client (Ollama, LM Studio); free-text goal → skills from the graph (and up to three new custom skills), shown as a suggestion to accept (D11); timeout, output validated against the graph, deterministic fallback. The UI shows whether a result came from the AI or the fallback, and why. `wiremock` tests: timeout, 5xx, 429, malformed JSON, unknown skill IDs, empty answer.

### 6. Provider picker ✅
Read providers from `llm.toml`; pick one on a settings page, the choice kept in SQLite (D13). Without a usable provider the suggest button still shows and runs the fallback (since D17).

### 7. Finish ⏳
Preset goals (✅ done, D15: `data/presets.json`; a picked preset becomes a suggestion; the edit form offers preset goals; the AI fallback uses a matching preset; the goal card always shows, its AI button only with a model), multiple goals per profile (✅ committed, D16: each goal has its own skills, gap and path; the profile page shows one selected goal; a skill shared by goals is learned once, to the highest level, and marked shared; committed before its follow-up at the human's request; its tests for the goal store functions and the goal routes ✅ committed), single suggest button (✅ committed, D17, follow-up to D16: drop the preset picker, so a preset is chosen only through the goal text, and move one suggest button with its suggestion under the goal picker. The button always shows: "✨ Suggest skills (AI)" with a model, otherwise "Suggest skills", which falls back to the goal's matching preset, then to skill names in the goal. Remove the `/suggestion/preset` route, `agent::from_preset`, `Source::Preset` and `Presets::get`; the separate "Skills for your goal" card goes; migration 0007 deletes stored preset suggestions), hide the replan preview and the left-out skills (✅ committed, D18: a ✕ on each, remembered per goal; migration 0008), demo seed data (✅ committed, D19: `cargo run -- seed-demo` adds made-up profiles to a database without any), AI retry and pause (✅ committed, D20: one retry on 429/5xx within the timeout; after 3 failures in a row, a 60 s pause the fallback reports), path export as Markdown (✅ committed, D21: a download link by the path's progress; the saved path as a checklist), extensions (first, ✅ done: add, edit and remove custom skills on a `/skills` page; rename and reparent with the existing checks; removing a skill used by profiles asks once, then removes it everywhere in one transaction; a skill with children can't be removed), README (✅ committed: stack, how to run, what it does, tests, how it was built), cleaned session logs (✅ committed: `scripts/scrub-logs.py` into `.worklog/sessions/`; re-run as the last step before submitting, so the latest sessions are in), demo video (≤ 3 min, all five capabilities).

## Settled

- Free-text goals first; preset goal templates as the fallback.
- No secrets in SQLite and no OS keychain; the key lives only in `llm.toml` (D2).
- Levels are named: None, Beginner, Intermediate, Advanced.
- A profile stores total years of experience, a current level per skill, and an optional goal (role, project or stack, plus free text). Profiles can be deleted.
- All skills, taxonomy and custom, live in the database; custom skills are shared by all profiles, and the database assigns their IDs (D7).
- Path: parents before children, each family together, siblings alphabetically (ignoring case). A step is a `Gap` until step 4 adds a status.
- One page per profile: a summary of the details (edited on their own page), then two columns: skills and goal skills, then the learning path: one list in learning order, each step showing have → need and why, with Remove; left-out skills below with Restore. Skills are picked from an autocomplete list (`<datalist>`) in family order. Until the LLM (step 5), and as its fallback, the goal's skills are picked by hand.
- Gap analysis: prerequisites need the same level as the skill that pulls them in; prerequisites only for skills the user is missing; removed skills stay removed, even as prerequisites, until the goal asks for them again (added by hand or through an accepted suggestion); one entry per skill (highest level, `Goal` over prerequisite).

## Open

- Nothing yet.

## Later, if time allows

- Login and authentication (skipped to save time, D6).
