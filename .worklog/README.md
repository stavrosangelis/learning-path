# Work log

Decisions that shaped this solution, and why. Each one is traceable in git:

```
git log --grep="Decision: D1" --oneline
git log --oneline -- .worklog/README.md
```

## About your build

| | |
|---|---|
| Stack you built in | Rust (axum, askama, htmx, SQLite) |
| Interface (API, CLI, UI, other) | Web UI |
| Coding agent(s) and model(s) | Claude Code, Claude Opus 5.5 |
| LLM used in the agent feature | Local (Ollama / LM Studio, qwen3 14B) through an OpenAI-compatible API; an Anthropic entry is accepted in `llm.toml` but not called yet |
| Extensions built, if any | AI retry and pause, Markdown export of the path, custom skills page, several goals per profile, preset goals, model picker, hiding the replan preview and left-out skills, demo data |

## Decisions

### D1. Rust with a server-rendered web UI
- **When:** day 1 · **Area:** architecture
- **Context:** The stack had to come from my "far" tier (Rust or Elixir). The demo has to show five capabilities on screen in three minutes.
- **Options considered:** Elixir + Phoenix LiveView; Rust + JSON API + SPA; Rust + axum + askama templates + htmx; Rust CLI.
- **Choice:** Rust, axum, askama, htmx, SQLite.
- **Why:** Rust's type system makes idiomatic code easy to show and judge (enums, `Result`, traits). Server-rendered HTML with htmx gives a demo-friendly UI without a second language or build chain. SQLite needs no setup on the judge's machine. Trade-off: LiveView would have produced a richer UI faster.
- **Agent's role:** The agent read the starter kit, proposed both stacks and recommended Rust with this UI approach. I confirmed Rust (my preference) and insisted on a web UI over a CLI.

### D2. LLM settings in a local, gitignored config file; local models by default
- **When:** day 1 · **Area:** agent setup, security
- **Context:** The agent feature needs a provider, model and sometimes a key, but no secret may live in the repo, logs or stored data. My chat subscription does not include API access.
- **Options considered:** `.env` file; settings and key in SQLite via a setup wizard; OS keychain for the key; a gitignored `llm.toml` with a committed `llm.example.toml`.
- **Choice:** `llm.toml` (gitignored), read on start, offering the configured providers. Ollama and LM Studio are the defaults (no key); Anthropic is optional. The example file recommends models for this task.
- **Why:** Keeping the key in SQLite would break the "no secrets in stored data" rule. A keychain is platform-specific, and judges may not run macOS. A config file works everywhere and stays out of git. Local models mean the project runs with no account at all.
- **Agent's role:** I first proposed a setup wizard storing access info in SQLite; the agent pointed out that breaks the rule and suggested a keychain. I overruled the keychain on portability grounds and chose the config file. I also asked for model guidance in the example file.

### D3. Quality gates from the first commit
- **When:** day 1 · **Area:** tooling, agent setup
- **Context:** Code is judged on how idiomatic it is, and I haven't written Rust in years, so I need fast, automatic feedback on the agent's output too.
- **Options considered:** rely on review; CI only; strict lints + pinned toolchain + agent hooks + CI.
- **Choice:** Pinned toolchain, clippy `pedantic` plus no `unwrap`/`expect` outside tests, a Claude Code hook that formats Rust files on edit and blocks `git commit` unless fmt, clippy and tests pass (and if `llm.toml` is staged), and the same checks in GitHub Actions.
- **Why:** Mistakes get caught at the moment they're made, not in review. The pinned toolchain makes the build reproducible for judges. Trade-off: commits are slower, and pedantic clippy is sometimes noisy (two lints allowed).
- **Agent's role:** The agent proposed and wrote the hooks, lint set and CI; I reviewed them.

### D4. Custom skills get IDs from 100000 up, with unique names
- **When:** day 1 · **Area:** data model
- **Context:** Users and the agent can add skills that aren't in the graph (e.g. Rust). Those skills need IDs that never clash with the graph's, and the agent must not create a duplicate of a skill that already exists under the same name.
- **Options considered:** a separate ID type for custom skills; string slugs; one numeric ID space with a reserved range for custom skills.
- **Choice:** One `SkillId` type. Graph IDs must be below 100000; custom skills get the next ID from 100000 up, and IDs are unique (checked on every insert in memory, a primary key in SQLite). Skill names are also unique, ignoring case and surrounding whitespace, across graph and custom skills.
- **Why:** One ID type keeps gap analysis and paths simple: they don't care where a skill came from. The reserved range makes "is this custom?" a check on the ID itself, with no extra flag to keep in sync. Unique names stop "rust" and "Rust " from becoming two skills, which matters most when the LLM proposes skills.
- **Agent's role:** The agent proposed the reserved range; I asked for a unique constraint on custom IDs. The agent read that as unique names, and I kept both.
- **Looking back:** Partly superseded by D7: the database, not the in-memory graph, now assigns custom IDs.

### D5. sqlx for SQLite, with migrations and run-time checked queries
- **When:** day 1 · **Area:** storage
- **Context:** Profiles, levels, goal skills and custom skills need to persist. The web server is async (axum on tokio).
- **Options considered:** sqlx; rusqlite; diesel.
- **Choice:** sqlx with SQLite, schema in `migrations/*.sql` applied on start, queries checked at run time and covered by tests against in-memory SQLite.
- **Why:** sqlx is async, so it fits axum without wrapping blocking calls, and its migrations are plain SQL that anyone can read. rusqlite is blocking and needs a separate migration crate; diesel is a heavy ORM for an app this size. Compile-time checked queries would need extra tooling for judges and CI, so tests cover the queries instead. Stored rows go back through the domain's validating constructors, and the schema repeats the rules as CHECK constraints.
- **Agent's role:** The agent compared the three libraries and recommended sqlx with run-time queries; I agreed.

### D6. Several profiles, no login (for now)
- **When:** day 1 · **Area:** scope
- **Context:** The brief asks to store the skills of users (plural). Authentication is a big feature that earns no points by itself.
- **Options considered:** one single profile; several profiles chosen from a list, no login; accounts with login.
- **Choice:** Several profiles, picked from a list, with no login or authentication.
- **Why:** It shows the "users" part of the brief in the demo at a fraction of the cost of accounts. Login is skipped to save time and will be revisited if time allows.
- **Agent's role:** The agent proposed several profiles without login; I agreed and asked to keep login on the list to revisit.

### D7. All skills live in the database; `skills.json` seeds it
- **When:** day 1 · **Area:** data model, storage
- **Context:** The taxonomy came from a file and custom skills from the database, so the in-memory graph was a second copy that could drift from the database if a save failed.
- **Options considered:** keep the graph as a cache, write to the database first and update the cache only after a commit, under a lock; put every skill in one database table and build the graph from it when needed.
- **Choice:** One `skills` table. At startup the app validates `data/skills.json` and inserts any skill not yet stored. The database assigns custom IDs (next from 100000) and enforces unique names; the graph is built from the table per request (about 100 rows).
- **Why:** One source of truth means nothing to keep in sync: no cache, no lock, no ordering rule. The other tables can now reference skills with foreign keys, so the database itself rejects unknown skill IDs. Rust seeding keeps the JSON as the only copy of the taxonomy, validated on the way in.
- **Agent's role:** The agent first had the graph assign IDs in memory, then proposed a cache updated after each commit. I questioned why two copies were needed and proposed seeding the database from the JSON, which needs less code; the agent agreed, pointed out the foreign-key benefit, and recommended seeding in Rust over a generated SQL migration.

### D8. htmx through `hx-boost`, not page fragments
- **When:** day 2 · **Area:** UI
- **Context:** Editing skills on the profile page should not reload the page, and later changes must update the gap and path on the same page.
- **Options considered:** one endpoint per section returning an HTML fragment, with `hx-target` and `hx-swap` on each form; `hx-boost` on the page, which sends ordinary forms in the background and swaps in the new page.
- **Choice:** `hx-boost`. Handlers stay plain HTML forms with redirects; htmx is configured to also show 422 responses (rejected forms) and to keep the scroll position. htmx is saved in `static/` so the app runs offline.
- **Why:** No fragment templates or second response type per handler, so less code and fewer tests; every section, including the future gap and path, stays current after any change; the pages still work without JavaScript. Trade-off: each change sends the whole page.
- **Agent's role:** htmx was settled in D1. I asked for an autocomplete skill picker; the agent built boosting and the native `<datalist>` without asking first and flagged both for review.

### D9. Tailwind CSS and daisyUI, built without Node
- **When:** day 2 · **Area:** UI, tooling
- **Context:** The hand-written stylesheet looked plain. I like MUI, but it needs React, which D1 ruled out.
- **Options considered:** Beer CSS (Material Design 3, no build); Pico CSS (styles plain HTML); Web Awesome components; Tailwind alone with our own component classes; Tailwind with daisyUI; a Rust port of Tailwind.
- **Choice:** Tailwind v4 with the daisyUI 5 plugin, built by Tailwind's standalone CLI through `scripts/css.sh`. The CLI version is pinned and checksum-verified; the generated `static/app.css` is committed; the commit hook fails if it is out of date.
- **Why:** I didn't like the look of Beer or Pico. daisyUI gives ready components and themes on top of Tailwind, so pages look finished with little markup. The standalone CLI keeps Node out of the repo, and committing the CSS means running the app needs no CSS tools.
- **Agent's role:** The agent advised against MUI (a React frontend would contradict D1) and proposed the no-build libraries, recommending Beer CSS. I turned those down and leaned towards Tailwind; the agent proposed the standalone CLI and committing the output, and recommended its own component classes over daisyUI. I chose daisyUI and asked for the stale-CSS check in the hook.

### D10. A saved path, replanned by preview and apply
- **When:** day 3 · **Area:** data model, UI
- **Context:** The progress check must say when a step is done, what comes next and what happens when the path changes. A path recalculated on every page load can't do that: a finished skill just drops out of the gap.
- **Options considered:** keep the path computed and only mark skills done; save the path and replan automatically after every change, keeping the last diff; save the path, show the changes a replan would make as a preview, and apply them on request.
- **Choice:** Each profile's path is saved, step by step, with a todo or done status. On each page load the app compares a fresh plan with the saved one and lists the changes; one button applies them. Done steps always survive a replan; marking a step done also raises the user's level to the step's level, in one transaction, and undo puts the old level back.
- **Why:** The preview shows what a change to the goal or skills does before it happens, and needs nothing extra stored: the diff is recalculated each time. The replan rules are a pure function, so the "done steps survive" invariant is property-tested. Trade-off: changes take one more click to reach the path.
- **Agent's role:** The agent proposed saving the path, the replan rules and both replan styles, recommending preview and apply; I approved it.

### D11. The agent suggests goal skills; a person accepts them
- **When:** day 3 · **Area:** agent feature
- **Context:** The agent must change the experience and keep working when the LLM is slow, wrong or missing. The goal is free text; the gap analysis needs skills from the graph.
- **Options considered:** the LLM writes the path itself; the LLM turns the goal into goal skills, added straight away; the same, shown as a suggestion to accept. For skills outside the graph: ignore them, or let the agent propose custom skills.
- **Choice:** One button sends the goal text and the skill names to the LLM, which answers in JSON. Every name is checked against the graph, levels are parsed, and duplicates and extras are dropped; up to three new custom skills may be proposed, each under a valid parent. On a timeout, an HTTP error, unreadable output or no usable skill, a deterministic fallback matches skill names in the goal text. The result is saved as a suggestion that says whether it came from the AI or the fallback, and why; the user accepts it (or drops items, or dismisses it) before anything changes. The LLM sits behind a one-method trait, so the agent logic is tested without a network.
- **Why:** The gap analysis and path stay deterministic and testable; the LLM only does what it is good at, reading intent. Validating against the graph means a wrong answer can't put unknown skills in a profile. Custom skills make "learn Rust" work although Rust isn't in the graph. Trade-off: one more click than adding straight away.
- **Agent's role:** The agent proposed the design, the fallback and custom skills from the agent; I agreed to custom skills and chose a suggestion with an Accept button over adding straight away.

### D12. reqwest, toml and wiremock
- **When:** day 3 · **Area:** dependencies
- **Context:** The agent calls an HTTP API, reads `llm.toml`, and must be tested against timeouts, server errors and bad answers.
- **Options considered:** hyper directly or reqwest for HTTP; toml for the config; a hand-written fake server or wiremock for tests.
- **Choice:** reqwest (JSON and rustls only, no default features), toml, and wiremock as a dev-dependency.
- **Why:** reqwest is the standard async client and handles timeouts and TLS for hosted providers; hyper alone would mean more code. wiremock gives real HTTP failures (delays, status codes, bad bodies) in a few lines per test.
- **Agent's role:** The agent proposed the three crates; I approved them.

### D13. Models listed from llm.toml; the choice kept in SQLite
- **When:** day 3 · **Area:** agent setup, storage
- **Context:** With Ollama and LM Studio both running, the user wants to switch model in the UI, and to see no agent card when no model is set up.
- **Options considered:** list the models each server reports; list only what `llm.toml` names. Keep the choice in memory, in SQLite, or by rewriting `llm.toml`.
- **Choice:** A settings page lists the providers and models in `llm.toml`; the chosen provider's name is stored in SQLite, and `active` in `llm.toml` is the default. The agent card is hidden when no usable provider is configured; a configured server that is down still shows it, and suggestions fall back.
- **Why:** `llm.toml` stays the one place that says what may be used, and the app never writes it (it may hold a key). A provider name is not a secret, so SQLite may keep it across restarts.
- **Agent's role:** The agent proposed listing the servers' models; I kept the list to `llm.toml` and the preference in SQLite. I chose to hide the card only when nothing is configured, as the agent recommended.

### D14. OpenAI's chat types from async-openai; sending stays ours
- **When:** day 3 · **Area:** agent, dependencies
- **Context:** Hand-written request and reply types could drift from the API; a thinking setting the servers ignored made Ollama take ~110 s.
- **Options considered:** keep our own types; the async-openai client; only its chat types (`chat-completion-types`), sent with our reqwest call.
- **Choice:** Only the types. Requests and replies are the spec's, so a reply missing required fields is rejected; `reasoning_effort: none` is a typed value.
- **Why:** Its client loses the HTTP status when an error body isn't OpenAI-shaped (LM Studio's isn't), and it reads `OPENAI_API_KEY` from the environment, which would be sent to local servers. Our call keeps every failure's reason for the UI.
- **Agent's role:** I asked for the package to enforce compatibility; the agent found the status and key issues in its client and proposed using only the types.

### D15. Preset goals as suggestions, and in the fallback
- **When:** day 5 · **Area:** agent, data
- **Choice:** Committed `data/presets.json` (goal and skills, built-in skills only, checked at startup). Picking a preset makes a suggestion (source `preset`) to accept or trim; the edit form offers preset goals as you type; when the AI fails and the goal matches a preset, the fallback uses its skills, not only names found in the goal.
- **Why:** Without a model the app still gets a full goal in one click, through the same accept flow. Built-in skills can't be renamed or removed, so presets never go stale.
- **Options considered:** apply a preset at once; via the suggestion; only fill the goal text. Show presets always, or only with the AI off.
- **Agent's role:** The agent proposed the file and applying presets at once; I chose the suggestion flow, and agreed to always show presets and to use them in the fallback.

### D16. Several goals per profile, one shown at a time
- **When:** day 6 · **Area:** data, UI
- **Choice:** Goals get their own table; skills needed, left-out skills, the path and the suggestion belong to a goal, levels to the profile. The edit page adds, rewords and deletes goals; the profile page shows the selected goal, stored on the profile so every route keeps its URL. A skill two goals need is marked shared, aimed at the highest level any of them needs, and marked done in every goal at once. The migration rebuilds the profile tables empty (dev data only); skills stay.
- **Why:** Skills from several goals were mixed in one list and one path. Keeping the selection on the profile kept the change small; two tabs on one profile share it.
- **Options considered:** goal in every URL; selection stored on the profile. Carry old data over, or start the profile tables empty.
- **Agent's role:** I asked for goal buckets with one goal shown at a time, a path per goal and a shared marker, and agreed to the agent's highest-level rule for shared skills. The agent chose the stored selection, and the empty rebuild where I left it open.

### D17. One suggest button; presets only through the goal text
- **When:** day 6 · **Area:** agent, UI
- **Choice:** The preset picker and its suggestion source go; one suggest button sits with its suggestion under the goal picker. It reads "✨ Suggest skills (AI)" with a model, else "Suggest skills", which runs the fallback: the goal's matching preset, then skill names in the goal. A new migration deletes stored preset suggestions; the old CHECK still allows the value.
- **Why:** With several goals, a suggestion belongs to the selected goal, so it should come from that goal's text, not from a separate pick. One button means one action. Preset goal texts are still offered on the edit form, so a preset is one pick away.
- **Options considered:** keep the picker beside the button; drop it. Rebuild the table to tighten the CHECK, or only delete the rows.
- **Agent's role:** I proposed dropping the picker and one button under the goal picker; the agent agreed, and chose deleting the rows over a table rebuild.

### D18. Hiding the replan preview and the left-out skills is remembered
- **When:** day 6 · **Area:** data, UI
- **Choice:** Each has a ✕. The goal stores the fingerprint of the changes hidden; the preview shows again once the changes differ. The left-out skills stay hidden until another skill is left out. The first "create the path" preview can't be hidden. A skill the goal asks for again, by hand or through an accepted suggestion, is no longer left out.
- **Why:** Every action reloads the page, so a hide kept only in the browser would undo itself on the next click. With the list hidden, accepted skills that were still left out gave no path and no sign why.
- **Options considered:** remember per goal; browser only; a ✕ per left-out skill.
- **Agent's role:** I asked for the ✕ buttons; the agent asked how hiding should last, and I chose to remember it, as it recommended. The agent chose the fingerprint and not offering the ✕ before a path exists. I reported the missing path; the agent traced it to left-out goal skills.

### D19. Demo data from a seed command
- **When:** day 6 · **Area:** data, tooling
- **Choice:** `cargo run -- seed-demo` adds two made-up profiles through the app's own store and planning code, then exits. It refuses a database that has profiles; if a step fails, the profiles it added are deleted. The demo covers a partly done path, a goal matching a preset for the fallback, and a path waiting to be created.
- **Why:** The demo video shows all five capabilities without setting them up by hand, and seeding never mixes with real data.
- **Options considered:** a seed command; seed on every start when empty; a SQL file; a JSON file of demo data.
- **Agent's role:** The agent proposed an opt-in seed command and I agreed; the agent chose the demo content, the refusal on a non-empty database and data in code, checked by the compiler and by tests.

### D20. Retry once, then pause the AI after repeated failures
- **When:** day 6 · **Area:** agent
- **Choice:** A wrapper around any LLM client: a rate limit or server error is retried once after 1 s, both tries within the one timeout; after 3 failed calls in a row, calls stop for 60 s and the fallback says the AI is paused and for how long. A success resets the count. The wrapper keeps its state in memory, per provider.
- **Why:** A brief overload often passes in a second; a down provider made every click wait for it to fail. A wrapper behind the same trait leaves the clients and the agent unchanged.
- **Options considered:** retries inside the client; a wrapper; honouring `Retry-After`; storing the pause in SQLite.
- **Agent's role:** The agent proposed it as an extension that strengthens the failure handling and chose the numbers; I picked it from its list.

### D21. The learning path as a Markdown file
- **When:** day 6 · **Area:** UI
- **Choice:** "Download (Markdown)" next to the path's progress serves the selected goal's saved path as a numbered checklist: done steps ticked, have → need, why each step is there, and what's next. It is rendered from the page's own path view with an askama text template.
- **Why:** A path is worth keeping outside the app: in notes, an issue or a pull request. Markdown reads well as plain text and renders as a checklist on GitHub.
- **Options considered:** Markdown; JSON; CSV; a printable page.
- **Agent's role:** The agent proposed it with the AI retry as small extensions that show well on video; I picked both. The agent chose the format and reusing the path view.

## Anything else

- **Left out for time:** login (D6) and a client for Anthropic's API: `llm.toml` accepts the entry, and Settings shows it as not supported yet.
- **Next, with more time:** the AI suggesting concrete tasks for each step of the path, with the same checks and fallback; structured logging with `tracing` instead of `eprintln!`.
