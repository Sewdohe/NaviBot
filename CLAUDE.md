# CLAUDE.md

Working notes for AI assistants (and humans) on NaviBot. Verified against the code on 2026-12-25 (v1.2.0 + web panel).

## Commands

```bash
cargo run                # run the bot + TUI (needs .env with DISCORD_TOKEN)
cargo run -- --demo      # everything with made-up data; no token, no Discord, temp folder
cargo run -- --headless  # no TUI, logs to stdout
cargo test
cargo clippy --all-targets   # CI fails on warnings
```

Use `--demo` for trying changes. Running with the real `.env` logs in to the real server and re-uploads its slash commands.

Releases: push a `v*` tag; `.github/workflows/release.yml` builds linux/linux-arm64/windows/macos zips, which `src/updater.rs` downloads for in-app self-update (`U` in the TUI).

## What it is

A self-hosted Discord bot: a Rust binary (poise/serenity + mlua Lua 5.4 + rusqlite + ratatui) that runs Lua plugins from `plugins/`. Each operator runs their own copy with their own bot token and manages it from the terminal UI. It is meant to run as one instance per Discord guild.

## Source map

| Path | Role |
|---|---|
| `src/main.rs` | Entry. CLI flags, starts the bot thread (tokio) and the TUI, and the **admin loop** that maps each `AdminCommand` to an `Admin` method. |
| `src/admin.rs` | `Admin`: everything an operator can do (reload, plugins, settings, database, cache). **The TUI and web panel both use it; put new operations here.** |
| `src/web.rs` + `src/web/*` | Web panel (axum). `web.rs` = settings/start/stop, `auth.rs` = password + sessions, `routes.rs` = API, `assets/` = the page (plain HTML/CSS/JS, embedded in the binary). |
| `src/hub.rs`, `src/log.rs` | `LogHub` fans log lines out to the TUI, browsers and stdout. `log::error/warn` log from anywhere; never use `println!` (it corrupts the TUI). |
| `src/demo.rs` | `--demo` mode and its fake data. |
| `src/types.rs` | Shared types: `Data`, `BotEvent` (bot→TUI), `AdminCommand` (TUI→bot), config schema types, `PermLevel`, `DiscordState`. |
| `src/engine.rs` | `init()`: builds the Lua VM, opens `navi.db`, creates the `navi` global, calls each `engine/*::register`. |
| `src/engine/plugins.rs` | Plugin loader (topo-sorted by `navi.depends_on`), bakes in `core/*.lua` via `include_str!`, guards the global `on_message`, builds and uploads slash commands. |
| `src/engine/registry.rs` | `navi.register`, `navi.create_slash` (+ autocomplete extraction), `navi.depends_on`. |
| `src/engine/db.rs` | SQLite kv store bindings + the Lua `navi.db.*` wrapper (auto-namespacing), `navi.json`. |
| `src/engine/config.rs` | `navi.register_config` → `ConfigRegistry`. Also `validate`, `save` and `edit_list`, used for every edit. |
| `src/engine/widgets.rs` | `navi.register_widget` rendering and the Lua console, both with a time limit. |
| `src/engine/perms.rs` | Role→level mappings, `navi.check_perm/require_perm/get_perm_level`. Server owner is automatically `owner`. |
| `src/engine/messaging.rs`, `discord.rs` | Sending messages/embeds, roles, members, channels, bot status. |
| `src/engine/intervals.rs` | Timed intervals; cancelled on every reload. |
| `src/events.rs` + `src/events/*` | Serenity event → Lua bridge (messages, slash, autocomplete, components, modals, reactions, members, voice, guild cache). |
| `src/tui.rs` + `src/tui/*` | Dashboard: `draw.rs` (largest file), `input.rs` (keys), `state.rs`. |
| `src/*/tests.rs` | Engine, web and TUI tests. `engine::tests::bot(&[(name, lua)])` gives you a real engine with those plugins. |
| `src/updater.rs` | GitHub-release self-updater. |
| `core/*.lua` | Built into the binary: event bus, component and modal handler registries. Editing these needs a recompile. |
| `plugins/*.lua` | Shipped plugins: automod, economy, leveling, stats, utils, verification, warns. |
| `navi_api.lua` | EmmyLua type stubs; **the authoritative Lua API list**. Not loaded at runtime. |
| `docs/` | Plugin-author docs (index → sections). Keep in sync with `navi_api.lua`. `lua_api_refrence.md` is the same pages joined into one file, and the GitHub wiki has an older single-page copy. |

## Key mechanics

- **Threads:** bot thread and TUI thread talk over unbounded mpsc channels. The Lua VM sits in `Arc<Mutex<Lua>>`; every event handler locks it. Never hold the lock across an `.await`. Lua callbacks that hit Discord (`ctx.reply`, etc.) `tokio::spawn` the HTTP call.
- **Reload (`r`):** cancels intervals, clears listeners, slash commands, widgets and settings schemas, re-runs core + all plugins in the same VM, then re-uploads slash commands. Lua globals a plugin set are **not** cleared.
- **Load order:** alphabetical, except that `navi.depends_on("x")` (found by scanning the source text) loads `x` first. A plugin that errors is skipped and reported; the rest still load. Plugins listed in `plugins/.disabled.json` are skipped.
- **Slash commands:** a plugin with one command → top-level `/name`. A plugin with 2+ → `/plugin subcommand`. Commands are registered **per guild** (`set_commands` for every guild) on start and reload. `!sync` and `!reload` are prefix commands in `src/commands.rs`.
- **Database:** one table, `kv_store(key TEXT PRIMARY KEY, value TEXT)`. `navi.db.get/set` prefix keys that have no `:` with the calling plugin's filename (via `debug.getinfo`). Keys that already contain `:` are used as-is. Config lives at `config:<plugin>:<key>`. List configs live at `config:<plugin>:<key>:<N>` + `:_count`, with JSON items. `navi.db.query(sql)` rows have every column by name, plus the first two as strings `key`/`value`. Up to v1.2.0 un-prefixed keys were all stored under `global:`; `get` still falls back to that.
- **Web panel:** off by default, settings in `web.json` (0600, Argon2 hash). Every `/api` route except login needs a session, and every non-GET needs the `X-Navi` header (CSRF). The page builds DOM with `el()`, which never parses HTML; keep it that way because names and logs come from Discord users. The CSP blocks inline scripts and styles. The Lua console is deliberately not in the web panel.
- **Permissions:** levels are user < helper < moderator < admin < owner. Mappings are stored as a list config under the `permissions` pseudo-plugin.

## Limits and gotchas (read before building)

1. **One instance per guild, by design.** Config keys, permission mappings, XP, balances and the TUI cache ignore `guild_id`. That is intended: each server runs its own NaviBot. Don't build per-guild isolation.
2. **Plugins are not sandboxed.** The VM is `StdLib::ALL_SAFE | DEBUG`, so plugins get `io` and `os` and can read `.env` (the token) or delete files. Community plugins from the manifest (`Sewdohe/navibot-plugins`) are downloaded and run with no review or signature.
3. **Old commits contain `navi.db`.** It is no longer tracked, but the public history still has it (member IDs, balances; no token).
4. Raw `navi.db.query` takes any SQL string, so string-built queries can be injected if they include user input.
5. Slash upload loops over every guild on each reload. That's fine for a few servers; it would hit rate limits at scale (global commands would be better).
6. Adding a second slash command to a one-command plugin renames the first (`/stats` → `/stats stats`).
7. Discord IDs from Lua go through `util::parse_id`: serenity panics on ID 0.

## Adding a plugin

Create `plugins/<name>.lua`, use `navi.register_config`, `navi.create_slash`, `navi.register` and `navi.on`/`navi.emit` (see `navi_api.lua` + `docs/`). Press `r` in the TUI. New slash commands sync automatically on reload.

## Repos

- Engine: github.com/Sewdohe/NaviBot (public).
- Plugin manifest: github.com/Sewdohe/navibot-plugins (public), `manifest.json` fetched by the TUI plugin browser.
