# Web Panel

*Needs a version after v1.2.0. Until the next release, build it from source.*

Manage the bot from a browser. It has the same look and hotkeys as the terminal UI, and works on a phone.

## Turning it on

1. In the TUI press `w`.
2. Press Enter on **Web Panel** and choose a password (at least 8 characters).
3. Open the address it shows, by default <http://localhost:6284>.

It is **off** until you do this. The settings are saved in `web.json` next to the bot.

| Setting | Meaning |
|---|---|
| Web Panel | On or off |
| Who can open it | *This computer only* or *Anyone on your network*. Everyone needs the password either way. |
| Port | From 1024 to 65535 |
| Password | Only a hash of it is stored. Changing any setting signs everyone out. |

Forgot the password? Set a new one in the TUI.

## What it does

- **Home:** status, messages per minute, and [plugin widgets](widgets.md)
- **Logs:** live, with a filter
- **Config:** every plugin setting, including lists, with pickers for channels and roles
- **Plugins:** turn on or off, view the code, delete, and install from the community list
- **Commands:** every slash command and its options
- **Server:** roles with member counts, channels, categories
- **Database:** search, edit and delete saved data, and download a backup

The Lua console is only in the TUI on purpose: it can run anything on your machine.

## Opening it from outside your network

The panel speaks plain HTTP, so don't forward its port straight to the internet. Put it behind a reverse proxy that adds HTTPS (Caddy, nginx, Traefik, Pangolin, Cloudflare Tunnel). The proxy should send `X-Forwarded-Proto: https`, which most do by default; the login cookie is then marked HTTPS-only.

Five wrong passwords in a row pause sign-ins for 30 seconds, for everyone.

## Without a terminal

`navi_bot --headless` runs without the TUI and logs to stdout. It uses the saved `web.json`, or these variables:

| Variable | Meaning |
|---|---|
| `NAVI_WEB_PASSWORD` | Turns the panel on with this password |
| `NAVI_WEB_PORT` | Port, default 6284 |
| `NAVI_WEB_NETWORK` | `true` to accept connections from other machines |

There is a `Dockerfile` and a `docker-compose.yml` that use this. Put `DISCORD_TOKEN` and `NAVI_WEB_PASSWORD` in `.env`, then run `docker compose up -d --build`.

## Trying it without Discord

`navi_bot --demo` starts everything with made-up data in a temporary folder. It never connects to Discord or touches your real data.
