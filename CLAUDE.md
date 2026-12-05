# learning-path

A Rust web service that builds learning paths in an unfamiliar stack: skill profile → gap analysis → learning path → progress check, with an LLM agent feature that degrades gracefully. Hackathon entry ("Go beyond your stack"). Full brief: `docs/CHALLENGE.md`.

## Hard rules (from the challenge, non-negotiable)

- **Never keep a secret.** No keys, tokens or `.env` values in the repo, in logs, or in the data the service stores (SQLite included). The LLM key lives only in the gitignored `llm.toml`; `llm.example.toml` is the committed template. Never read, print or log `llm.toml`.
- **Never rewrite history.** No squash, rebase, amend of pushed commits, or force-push.
- **No client code or client data**, in code, seed data, examples or tests.
- **All five core capabilities must keep working:** skill profile, gap analysis, learning path, progress check, agent feature.
- The skill graph is `data/skills.json` (`id`, `name`, `parent_id`; max depth 2). Skills outside it (e.g. Rust) can be added by the user or the agent.

## Decision log (`.worklog/README.md`)

- Real choices only, IDs in order: `D1`, `D2`, …. Keep the file under 200 lines.
- Add the entry **in the same commit as the first code that carries it out** (or earlier). Never batch entries at the end.
- Every commit that carries out a decision ends with one trailer line per decision: `Decision: D4`.
- Fill "Agent's role" honestly: what the agent proposed, where the human steered or overruled.
- No names, paths, emails or account IDs in the log.

## Code acceptance criteria

New code (feature, fix, refactor) is done only when it meets all of these:

- **Minimal.** Build only what was asked, with the least code that works. Nice-to-haves are suggested, never built; the human decides.
- **Reuse.** If the logic already exists, extract a helper and call it; don't reimplement.
- **SOLID, Rust-style.** One responsibility per module/type/function; depend on traits only at real boundaries (LLM, storage), not speculatively; trait impls honour the trait's contract; keep traits small.
- **Readable.** Idiomatic, rustfmt-clean. Comments only for the *why* (constraints, workarounds, invariants), never restating the code.
- **Root cause.** Bug fixes address the cause, not the symptom.
- **Secure and correct.** Validate all external input (HTTP, LLM output, files) at the boundary; handle every error path; keep stored data consistent (transactions where several writes belong together).
- **Focused.** No drive-by refactors or reformatting of unrelated code in the same change.
- **Smallest visibility.** Private or `pub(crate)` by default; `pub` only for what the API needs.
- **Migrations are append-only.** Never edit a SQLite migration that has already run; add a new one.
- **Docs in sync.** When an endpoint or config key changes, update `README.md` / `llm.example.toml` in the same change. When a module, folder or major file is added, moved or removed, update the map in `docs/CODEBASE.md`.

## Rust conventions

- Library crate (`src/lib.rs`) holds all logic; `src/main.rs` only wires config, state and the server.
- Errors: `thiserror` enums in the library, `anyhow` only in `main`. One app error type implements `IntoResponse`.
- No `unwrap`/`expect` outside tests (enforced by clippy). Propagate with `?`.
- Newtypes for IDs (`SkillId`); enums for levels and states (`Level`, `StepStatus`, `Goal`), matched exhaustively.
- Prefer iterators and borrowing over index loops and `.clone()`.
- Pure domain logic has no I/O, so it can be unit- and property-tested.
- The LLM sits behind a trait. Every LLM call has a timeout, validates its output against the skill graph, and has a deterministic fallback. The UI shows whether a result came from the AI or the fallback, and why.

## Testing

- Domain: unit tests next to the code, `proptest` for invariants (parents before children, done steps survive a replan).
- LLM clients: `wiremock` for timeout, 5xx, 429, malformed JSON, unknown skill IDs, empty answer.
- HTTP: axum routes through `tower::ServiceExt::oneshot` with in-memory SQLite.
- Order: write the code → human reviews → suggest and write its tests → commit. Code and tests land in the same commit.

## Commands

```
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
cargo run
scripts/css.sh        # after changing classes in templates/ or styles/app.css
```

A hook blocks `git commit` unless fmt, clippy and tests pass and `static/app.css` is up to date (`scripts/css.sh --check`), and rustfmt runs after each Rust file edit.

## Git commits

- **Never commit unless the human asks.** When work is ready, propose a commit message instead.
- Message format — what shipped, not how it works:
  ```
  type(scope): summary

  - feature or file touched
  - feature or file touched

  Decision: D4
  ```
  No prose on behaviour, rationale or edge cases (that belongs in code, tests, PR). Decision trailers per the decision log rules.

## Working with the human

- Explicit chat instructions override this file, except the Hard rules. If a chat instruction contradicts a Hard rule, flag it and don't act on it until the human confirms how to resolve it.
- If a request is ambiguous, ask one question before coding instead of guessing.
- When reporting "done", say which checks ran (fmt, clippy, test) and what is still unverified.
- The human works on this part-time: keep changes small, one concern per commit, and say what is left.
- `docs/PLAN.md` is the order of work: update a step's status when it starts, goes into review or is committed, and record changes to scope or order.
- Propose before adding a dependency or making an architectural choice; those become decision log entries.
