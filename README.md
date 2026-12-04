# learning-path

Build a learning path into an unfamiliar stack: record your skill profile and goal, see the gap against a skill graph, follow a path, track progress. An LLM turns free-text goals into skills and explains each step, and when it's unavailable a deterministic fallback takes over.

**Stack:** Rust (axum, askama, htmx, SQLite).

## Run it locally

Requirements: [rustup](https://rustup.rs). The toolchain version is pinned in `rust-toolchain.toml` and installs on first build.

```
cargo run
```

*More (LLM setup, the web UI, tests) as the build progresses.*

## Challenge material

- `docs/CHALLENGE.md`: the challenge brief.
- `data/skills.json`: the skill graph.
- `.worklog/README.md`: the decision log.
