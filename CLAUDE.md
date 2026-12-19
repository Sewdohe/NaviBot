# CLAUDE.md

Working notes for AI assistants (and humans) on NaviBot. Verified against the code at v1.1.0 (2026-12-19).

## Commands

```bash
cargo run              # run the bot + TUI (needs .env with DISCORD_TOKEN)
cargo check            # compile check (clean as of 2026-12-19)
cargo build --release  # release binary
```

No test suite. Releases: push a `v*` tag; `.github/workflows/release.yml` builds linux/linux-arm64/windows/macos zips, which `src/updater.rs` downloads for in-app self-update (`U` in the TUI).

## What it is

A self-hosted Discord bot: a Rust binary (poise/serenity + mlua Lua 5.4 + rusqlite + ratatui) that runs Lua plugins from `plugins/`. Each operator runs their own copy with their own bot token and manages it from the terminal UI. It is meant to run as one instance per Discord guild.

## Source map

| Path | Role |
|---|---|
| `src/main.rs` | Entry. Spawns the bot thread (tokio), runs the TUI on the main thread. Holds the **admin loop**: handles every `AdminCommand` (reload, cache refresh, config saves, list edits, plugin install, update). Also plugin-manifest fetch/download. |
| `src/types.rs` | Shared types: `Data`, `BotEvent` (bot→TUI), `AdminCommand` (TUI→bot), config schema types, `PermLevel`, `DiscordState`. |
| `src/engine.rs` | `init()`: builds the Lua VM, opens `navi.db`, creates the `navi` global, calls each `engine/*::register`, loads plugins. |
| `src/engine/plugins.rs` | Plugin loader (topo-sorted by `navi.depends_on`), bakes in `core/*.lua` via `include_str!`, guards the global `on_message`, builds and uploads slash commands. |
| `src/engine/registry.rs` | `navi.register`, `navi.create_slash` (+ autocomplete extraction), `navi.depends_on`, the `on_message` dispatcher. |
| `src/engine/db.rs` | SQLite kv store bindings + the Lua `navi.db.*` wrapper (auto-namespacing), `navi.json`. |
| `src/engine/config.rs` | `navi.register_config` → `ConfigRegistry` (what the TUI edits). |
| `src/engine/perms.rs` | Role→level mappings, `navi.check_perm/require_perm/get_perm_level`. Server owner is automatically `owner`. |
| `src/engine/messaging.rs`, `discord.rs` | Sending messages/embeds, roles, members, channels, bot status. |
| `src/engine/intervals.rs` | Timed intervals; cancelled on every reload. |
| `src/events.rs` + `src/events/*` | Serenity event → Lua bridge (messages, slash, autocomplete, components, modals, reactions, members, voice, guild cache). |
| `src/tui.rs` + `src/tui/*` | Dashboard: `draw.rs` (largest file), `input.rs` (keys), `state.rs`. |
| `src/updater.rs` | GitHub-release self-updater. |
| `core/*.lua` | Built into the binary: event bus, component and modal handler registries. Editing these needs a recompile. |
| `plugins/*.lua` | Shipped plugins: automod, economy, leveling, stats, utils, verification, warns. |
| `navi_api.lua` | EmmyLua type stubs; **the authoritative Lua API list**. Not loaded at runtime. |
| `docs/` | Plugin-author docs (index → sections). Keep in sync with `navi_api.lua`. |

## Key mechanics

- **Threads:** bot thread and TUI thread talk over unbounded mpsc channels. The Lua VM sits in `Arc<Mutex<Lua>>`; every event handler locks it. Never hold the lock across an `.await`. Lua callbacks that hit Discord (`ctx.reply`, etc.) `tokio::spawn` the HTTP call.
- **Reload (`r`):** cancels intervals, resets `navi.listeners`, re-runs core + all plugins in the same VM, then re-uploads slash commands. Old globals and tables a plugin set are **not** cleared.
- **Load order:** alphabetical, then topologically sorted by `navi.depends_on("x")`, found by scanning the source text, not by running it. The first plugin that errors **stops loading the rest**.
- **Slash commands:** a plugin with one command → top-level `/name`. A plugin with 2+ → `/plugin subcommand`. Commands are registered **per guild** (`set_commands` for every guild) on start and reload. `!sync` and `!reload` are prefix commands in `src/commands.rs`.
- **Database:** one table, `kv_store(key TEXT PRIMARY KEY, value TEXT)`. `navi.db.get/set` prefix keys that have no `:` with the calling plugin's filename (via `debug.getinfo`). Keys that already contain `:` are used as-is. Config lives at `config:<plugin>:<key>`. List configs live at `config:<plugin>:<key>:<N>` + `:_count`, with JSON items. `navi.db.query(sql)` returns only columns 0 and 1 as `{key, value}`.
- **Permissions:** levels are user < helper < moderator < admin < owner. Mappings are stored as a list config under the `permissions` pseudo-plugin.

## Limits and gotchas (read before building)

1. **One instance per guild, by design.** Config keys, permission mappings, XP, balances and the TUI cache ignore `guild_id`. That is intended: each server runs its own NaviBot. Don't build per-guild isolation.
2. **Plugins are not sandboxed.** The VM is `StdLib::ALL_SAFE | DEBUG`, so plugins get `io` and `os` and can read `.env` (the token) or delete files. Community plugins from the manifest (`Sewdohe/navibot-plugins`) are downloaded and run with no review or signature.
3. **`navi.db` is committed to git** (`.gitignore` says `navi.dv`, a typo), and the repo is public. Check what it holds before the next push.
4. Raw `navi.db.query` takes any SQL string, so string-built queries can be injected if they include user input.
5. Slash upload loops over every guild on each reload. That's fine for a few servers; it would hit rate limits at scale (global commands would be better).
6. `main.rs` is ~500 lines, mostly the admin loop's list-config code duplicated in three arms. It's a candidate for moving into `engine/config.rs`.

## Adding a plugin

Create `plugins/<name>.lua`, use `navi.register_config`, `navi.create_slash`, `navi.register` and `navi.on`/`navi.emit` (see `navi_api.lua` + `docs/`). Press `r` in the TUI. New slash commands sync automatically on reload.

## Repos

- Engine: github.com/Sewdohe/NaviBot (public).
- Plugin manifest: github.com/Sewdohe/navibot-plugins (public), `manifest.json` fetched by the TUI plugin browser.
