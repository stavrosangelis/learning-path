# learning-path

Build a learning path into an unfamiliar stack: record your skill profile and goal, see the gap against a skill graph, follow a path, track progress. An LLM agent turns a free-text goal into skills to learn, checked against the skill graph; when the LLM is slow, wrong or unavailable, a deterministic fallback takes over, and the page says which one answered and why.

**Stack:** Rust (axum, askama, htmx, SQLite), styled with Tailwind CSS and daisyUI.

## What it does

| Capability | Where |
|---|---|
| Skill profile | **Profiles**: name, years of experience, current skill levels, and one or more goals (a role, a project or a stack, in your own words). |
| Gap analysis | The profile page compares the selected goal's skills with your levels against the skill graph; missing parents are pulled in. Add or change goal skills, or leave a skill out of the path and restore it. |
| Learning path | The missing skills in learning order (parents first, each family together), each with have → need and why it's there. **Download (Markdown)** saves it as a checklist (`/profiles/{id}/path.md`). |
| Progress check | Mark a step done (your level rises) or undo it; the page shows what's next. When skills or the goal change, it previews the replan (added, dropped, changed steps) and applies it on one click; done steps survive. |
| Agent feature | **Suggest skills** turns the goal's text into skills to learn, from an LLM if one is set up. Its answer is checked against the skill graph; on a timeout, error or unusable answer, a fallback answers instead, and the page says which one did and why. A rate limit or server error is retried once; after 3 failures in a row the AI is paused for a minute. Nothing changes until you accept. |

Beyond the five: retry and pause for a failing AI, the path as a Markdown file, custom skills (added on the profile page; renamed, moved or removed on **Skills**), several goals per profile with shared skills learned once, preset goals, a model picker in **Settings**, hiding the replan preview and the left-out skills, and demo data.

## Run it locally

Requirements: [rustup](https://rustup.rs). The toolchain version is pinned in `rust-toolchain.toml` and installs on first build.

```
cargo run
```

Then open http://127.0.0.1:3000. The service listens on localhost only: there is no login yet.

To try it with demo data, seed a new database first: `cargo run -- seed-demo` adds two made-up profiles (one with a path partly done, one with a path ready to create), then exits. It refuses a database that already has profiles; to start over, delete `learning-path.db`.

| Environment variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | `sqlite://learning-path.db` | SQLite database; created on first run, with the skill graph loaded |
| `PORT` | `3000` | Port to listen on |
| `LLM_CONFIG` | `llm.toml` | LLM settings file (see below) |

## The AI agent (optional)

The app runs without any AI; suggestions then come from the fallback: the skills of the preset goal the goal's text matches, else the skills whose names it mentions. To use a local model, install [Ollama](https://ollama.com) or [LM Studio](https://lmstudio.ai), pull a model (e.g. `ollama pull qwen3:14b`), then:

```
cp llm.example.toml llm.toml   # gitignored: keep it out of git
```

Edit the providers and models in `llm.toml` to match what your server has, and restart. The terminal says on start which model is used, or why the AI is off. `llm.example.toml` explains each setting and which models fit.

**Settings** (in the top bar) lists the providers in `llm.toml` and lets you pick the model to use; the choice is kept in the database, and `active` in `llm.toml` is the default. Without a usable provider, suggestions come from the fallback.

A profile can have several goals, added on its edit page; each has its own skills and learning path. The profile page shows one goal at a time: pick it at the top. A skill two goals need is marked shared and learned once, to the highest level either needs.

On a profile with a goal, the suggest button under the goal picker asks the agent: **✨ Suggest skills (AI)** with a model, otherwise **Suggest skills**, which uses the fallback. To start from a preset goal, pick its text while typing the goal on the edit page. The suggestion is checked against the skill graph and shown with its source (the model, or the fallback and the reason); nothing changes until you add it to the goal's skills.

## Changing the styling

`static/app.css` is generated from the classes in `templates/` and committed, so running the app needs no CSS tools. After changing a template's classes or `styles/app.css`, rebuild it:

```
scripts/css.sh          # once
scripts/css.sh --watch  # while working, beside cargo run
```

The script uses Tailwind's standalone CLI, so Node isn't needed. On first use it downloads the pinned version into `bin/` and checks it against the release's checksums (macOS and Linux).

## Tests

```
cargo test                                # all tests, in-memory SQLite, no network
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

- **Domain** (`src/domain/`): unit tests next to the code, plus `proptest` for the path's invariants (parents before children, done steps survive a replan).
- **LLM client and agent**: `wiremock` stands in for the model server (timeout, HTTP 429 and 5xx, a reply that isn't chat JSON, an empty answer, no server); the retry and pause run on a paused clock. The agent's tests cover answers it can't use (not JSON, unknown skills or levels); each case ends in the fallback, with its reason on the page.
- **Storage and HTTP**: store functions and every route through `tower::ServiceExt::oneshot`, each test on its own in-memory SQLite.

CI (`.github/workflows/ci.yml`) runs the same checks on every push.

## How it was built

With Claude Code. `CLAUDE.md` holds the rules the agent works by; `.claude/` holds its hooks: rustfmt after every Rust edit, and a gate that blocks a commit unless fmt, clippy, the tests and the CSS check pass. `docs/PLAN.md` is the order of work, `docs/CODEBASE.md` a map of the code, and `.worklog/README.md` the decision log.

The agent's session logs are in `.worklog/sessions/`, including the planning session held in the starter kit's folder. `scripts/scrub-logs.py` copies them with the home folder, user name, emails, account IDs and any names given with `--redact` removed, and checks the copies afterwards.

## Challenge material

- `docs/CHALLENGE.md`: the challenge brief.
- `data/skills.json`: the skill graph.
- `data/presets.json`: preset goals and their skills (built-in skills only; checked at startup).
- `.worklog/README.md`: the decision log.
