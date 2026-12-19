---
phase: marking
progress: 0/17
name: "NaviBot Plugin Platform"
task: "Make NaviBot the one bot a server needs"
slug: 20261219-navibot
started: 2026-12-19T20:05:00Z
updated: 2026-12-19T20:20:00Z
principal_stated_goal: "I really want to flesh the bot out and try and get some users for it."
principal_stated_goal_source: prompt
---

# NaviBot

## Ideal State

### L3 · One sentence

A server admin runs one NaviBot for their guild and gets every feature the server needs from a catalog of polished plugins, and anyone can add a custom feature in a few lines of Lua.

### L2 · Summary

NaviBot is a self-hosted, one-instance-per-guild bot whose plugin catalog covers everything a community server uses.

- The default plugin catalog covers moderation, engagement, utility and fun with polished, consistent plugins.
- Admins and moderators configure everything without touching code.
- Plugins are safe to install: they cannot read the token or the host's files.
- Writing, testing and sharing a plugin takes minutes, not an afternoon.

### L1 · Full articulation

An admin downloads NaviBot, adds their token, and runs one instance for their server. From the TUI plugin browser they install what their community needs (moderation logs, tickets, leveling, giveaways, reminders, temp voice channels), and each plugin works on first install with sensible defaults, clear permission checks and a consistent look. A Lua author reads one page, writes a plugin, reloads it live, and can publish it to the community catalog, knowing the engine will not let it steal secrets. The euphoric surprise: an admin replaces three or four separate bots with one, and a hobbyist ships a custom feature the same evening they had the idea.

## Problem

NaviBot v1.1.0 works, but its catalog is thin next to the bots admins already use (no mod log, reminders, giveaways, custom commands, help command), some shipped plugins lack permission checks, plugins run unsandboxed with `io`/`os`, and `navi.db` is committed to the public repo.

## Out of Scope

Multi-server hosting from one instance (each guild runs its own instance by design), per-guild data isolation, paid tiers, and a web dashboard.

## Constraints

- One NaviBot instance per Discord guild (principal, 2026-12-19).
- Lua plugin authoring stays the extension model; existing plugin API keeps working or ships a migration note.
- Rust core + mlua + SQLite stay; no rewrite.

## Features

### F0 · Cross-cutting
Why: nothing about running NaviBot leaks secrets or lets a plugin harm the host.

- [ ] ISC-1: Anti: `navi.db`, `.env` and any database file are untracked and ignored in git.
- [ ] ISC-2: Anti: no SQL in plugins or core builds a query by string-joining user input.
- [ ] ISC-3: The bot token is never reachable from Lua.

### F1 · Per-server isolation
Why: retired 2026-12-19; one instance per guild makes it unnecessary.

- [ ] ISC-4: [DROPPED, see Decisions 2026-12-19]
- [ ] ISC-5: [DROPPED, see Decisions 2026-12-19]
- [ ] ISC-6: [DROPPED, see Decisions 2026-12-19]
- [ ] ISC-7: [DROPPED, see Decisions 2026-12-19]

### F2 · Configure without code
Why: an admin sets every plugin up without editing Lua or files.
Reach: TUI → `c` settings ; Discord → `/config` (fog)

- [ ] ISC-8: Every shipped and catalog plugin exposes its settings through `navi.register_config`.
- [ ] ISC-9: Anti: every admin or staff command checks permission with `navi.require_perm`.
- [ ] ISC-10: [DROPPED, see Decisions 2026-12-19]

### F3 · Safe plugins
Why: installing a community plugin cannot hurt the host.

- [ ] ISC-11: Plugins run without `io`, `os` file/exec access or `debug`-based escapes.
- [ ] ISC-12: One failing plugin does not stop the other plugins from loading.
- [ ] ISC-13: The operator can turn individual plugins on or off without deleting files.

### F4 · Plugin authoring
Why: a Lua author ships a working plugin in one sitting.

- [ ] ISC-14: A new author can follow one docs page from zero to a working slash command.
- [ ] ISC-15: `docs/` and `navi_api.lua` match the live API (no undocumented or dead functions).
- [ ] ISC-16: A plugin can be submitted to the community manifest with documented steps.

### F5 · Easy to run
Why: an admin gets their instance running and keeps it up.

- [ ] ISC-17: [DROPPED, see Decisions 2026-12-19]
- [ ] ISC-18: The README documents running NaviBot headless as a service that restarts after a crash or reboot.

### F6 · Users
Why: real servers are using it, which is the principal's stated goal.

- [ ] ISC-19: NaviBot has a public listing or showcase page and a support server.
- [ ] ISC-20: At least 5 guilds other than the principal's run a NaviBot instance.

### F7 · Plugin catalog
Why: the catalog covers what admins otherwise add other bots for.

- [ ] ISC-21: The catalog has a mod log, reminders, custom commands, giveaways, temp voice channels and a help command.
- [ ] ISC-22: Every catalog plugin works on first install with defaults and no Lua edits.
- [ ] ISC-23: Catalog plugins share one embed style and one error/denial message style.

## Not yet specified

- fog: does `/config` in Discord earn its build, or is the TUI enough for a one-instance operator? — resolves after other admins run it.

## Test Strategy

| isc | type | check | threshold | tool |
|---|---|---|---|---|
| ISC-1 | bash | db and .env untracked | exit 0 | `test -z "$(git ls-files navi.db .env)"` |
| ISC-2 | bash | no SQL built with format! in core | exit 0 | `cargo test no_formatted_sql` |
| ISC-3 | bash | Lua cannot read DISCORD_TOKEN | exit 0 | `cargo test token_not_reachable_from_lua` |
| ISC-8 | manual | each plugin's settings appear in the TUI | holds | TUI settings screen |
| ISC-9 | manual | each staff command refuses a non-staff user | holds | Discord test server |
| ISC-11 | bash | plugin calling io.open fails | exit 0 | `cargo test plugin_sandbox_blocks_io` |
| ISC-12 | bash | broken plugin does not block others | exit 0 | `cargo test bad_plugin_isolated` |
| ISC-13 | manual | disabled plugin does not load | holds | TUI + Discord test server |
| ISC-14 | manual | fresh author reaches a working command from getting-started | holds | docs walkthrough |
| ISC-15 | manual | docs and navi_api.lua match registered functions | holds | docs review |
| ISC-16 | manual | manifest submission steps work end to end | holds | docs walkthrough |
| ISC-18 | manual | systemd unit from README starts and restarts the bot | holds | systemctl |
| ISC-19 | manual | listing and support server are live | holds | browser check |
| ISC-20 | manual | at least 5 outside guilds run it | holds | principal report |
| ISC-21 | manual | each named plugin exists in the manifest | holds | manifest.json review |
| ISC-22 | manual | fresh install of each plugin works with defaults | holds | Discord test server |
| ISC-23 | manual | catalog embeds and denials look consistent | holds | Discord test server |

## Harness

```yaml
launch: cargo run            # TUI + bot; needs .env with DISCORD_TOKEN
ready: TUI log shows "Bot is Online!"
doctor: cargo check
drive: Discord test server (manual) until a headless mode exists
teardown: press q in the TUI
surface: tui + discord
```

## Decisions

- 2026-12-19: Users are Discord server admins and moderators first, Lua plugin authors second (principal).
- 2026-12-19: refined: one NaviBot instance per guild (principal: "navibot is meant to be run one instance per discord guild"). Dropped ISC-4–7 (per-server isolation), ISC-10 (per-server pickers) and ISC-17 (hosted invite link); replaced the earlier "hosted on the principal's PC" decision.
- 2026-12-19: refined: the focus is a fuller, polished default plugin catalog (principal: "fill in the default plugins repo with more useful and polished plugins"). Added F7.
- 2026-12-19: Absence review skipped on the first draft; run it before the next build.
- 2026-12-19: All criteria are open. No code has changed yet; this turn was a review and recommendations, and the build waits on the principal picking which plugins come first.
- 2026-12-19: Open, no code changed this turn (review only): ISC-1, ISC-2, ISC-3, ISC-8, ISC-9, ISC-11, ISC-12, ISC-13, ISC-14, ISC-15, ISC-16, ISC-18, ISC-19, ISC-20, ISC-21, ISC-22, ISC-23. Dropped by the one-instance-per-guild decision: ISC-4, ISC-5, ISC-6, ISC-7, ISC-10, ISC-17.
- 2026-12-19: Change record (ask: "go" on the two permission bugs, then mod log and help). Cause: `/setup_verification` and `/editembed` had no `navi.require_perm`; edit/delete/leave/voice events could only be caught by one global callback per bot. Fix: added admin checks to both commands; core/events.lua now bridges those callbacks to `navi.on` events (`member_leave`, `message_edit`, `message_delete`, `voice_state_update`), documented in docs/events.md; engine bumped to 1.2.0 (unreleased); catalog gained `modlog` and `help` with manifest entries and Lua mock tests in navibot-plugins/tests. Proof: 14/14 mock tests pass under lua5.4; `cargo check` clean. ISC-9 and ISC-21 progressed but stay open: ISC-9 still needs a sweep of every catalog staff command, ISC-21 still needs reminders, custom commands, giveaways and temp voice. Nothing tested in a live Discord server yet.
