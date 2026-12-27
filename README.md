# 🤖 Navi Engine

<img width="800" alt="The web panel's Home view, with server status, activity and plugin widgets" src="docs/images/web-panel-home.png" />

Navi Engine is a high-performance, enterprise-grade Discord bot framework. It pairs a lightning-fast Rust core with a hot-reloadable Lua plugin system and a built-in Terminal UI (TUI) dashboard. 

With Navi, you never have to recompile your Rust binary to add new bot features. Simply write a Lua script, drop it in the `plugins/` directory, and hit reload.

---

## ✨ Core Features

* **⚡ Rust + Lua Architecture:** Uses `poise`/`serenity` for rock-solid Discord API interactions, and `mlua` to execute Lua scripts at blazing speeds.
* **🖥️ Interactive TUI Dashboard:** A built-in terminal interface using `ratatui`. Features real-time color-coded logs, auto-scrolling, and a dynamic configuration menu with interactive dropdowns.
* **🌐 Web Panel:** The same dashboard in your browser or on your phone: live logs, settings, plugins and database. Off until you turn it on. [Setup](docs/web-panel.md)
* **📊 Plugin Widgets:** Plugins can draw their own panels on the dashboard with `navi.register_widget`. [Docs](docs/widgets.md)
* **🔥 Hot-Reloading:** Press `r` in the TUI to instantly reload all Lua plugins without disconnecting the bot.
* **🗄️ Smart SQLite Database:** Includes a built-in, thread-safe SQLite key-value store (`navi.db`). Database keys are automatically sandboxed and namespaced to the specific plugin requesting them to prevent data collisions.
* **📡 Decoupled Event Bus:** Plugins communicate via an inter-plugin event bus (`navi.on` and `navi.emit`), meaning plugins never directly depend on each other.
* **🎛️ Native UI Components:** Full support for spawning and handling Discord buttons and select menus directly from Lua.

---

## 🚀 Getting Started

### Prerequisites
* A Discord Bot Token.
* Rust and Cargo, or a ready-made build from [Releases](https://github.com/Sewdohe/NaviBot/releases).

> The web panel and plugin widgets are newer than v1.2.0. Until the next release, build from source to get them.

### Installation
1. Clone the repository.
2. Create a `.env` file in the root directory and add your bot token: `DISCORD_TOKEN=your_token_here`
3. Run the engine:
```bash
cargo run
```
   No token yet? `cargo run -- --demo` shows everything with made-up data.
4. The TUI will launch, and the engine will automatically execute any `.lua` files found in the `plugins/` directory.

---

## 🌐 Web Panel

Press `w` in the TUI, turn it on, and choose a password. Then open <http://localhost:6284>. It uses the same hotkeys as the TUI.

<img width="560" alt="Editing the leveling plugin's settings in the web panel" src="docs/images/web-panel-config.png" /> <img width="165" alt="The web panel on a phone" src="docs/images/web-panel-phone.png" />

To keep the bot running on a server without a terminal, use `navi_bot --headless` or the included Docker files. [Full setup](docs/web-panel.md)

---

## 📂 Writing Plugins

Every feature in Navi is a self-contained plugin. A plugin is simply a `.lua` file placed inside the `plugins/` folder. The engine reads these alphabetically and bakes them into the core at runtime.

Here is an example of a simple auto-responder plugin:

```lua
print("--- Loading Greeter Plugin ---")

-- 1. Register Configuration for the TUI Dashboard
navi.register_config("greeter", {
    { key = "welcome_message", name = "Welcome Message", description = "What the bot says", type = "string", default = "Hello there!" },
    { key = "log_channel", name = "Log Channel", description = "Where to send the logs", type = "channel", default = "" }
})

-- 2. Create a Slash Command
navi.create_slash("hello", "Says hello to the user", {}, 
---@param ctx NaviSlashCtx
function(ctx)
    local text = navi.db.get("config:greeter:welcome_message")
    ctx.reply(text)
end)

-- 3. Listen to Discord Events
navi.register(function(msg)
    if msg.author_bot then return end
    
    if msg.content == "ping" then
        navi.say(msg.channel_id, "pong!")
    end
end)
```

---

## 🛠️ Workspace & IDE Setup (Autocomplete)

To get full autocomplete, hover documentation, and type-checking in your editor (especially for Neovim/LuaLS or VSCode), you need the engine's EmmyLua annotations.

1. Grab the `navi_api.lua` file (contains all `---@meta` tags for the engine).
2. Place it anywhere in your project workspace **EXCEPT** the `plugins/` folder (e.g., in a `.types/` or `docs/` folder).
3. Your LSP will automatically read the global `navi` object and provide perfect autocomplete for things like `ctx.reply`, `navi.send_message`, and UI component tables!

---

## ⌨️ TUI Controls

* `q` - Shutdown the engine safely.
* `r` - Reload all Lua plugins.
* `h` - Home: status, activity and plugin widgets.
* `l` - Live logs (`/` filters them).
* `c` - Settings for every plugin.
* `p` - Plugins: turn them on or off, or install community ones.
* `w` - Web panel settings.
* `u` - Refresh channels, roles and members.
* `U` - Update NaviBot.
* `:` - Lua console.
* `?` - All keys.
* `Up/Down/Enter` - Navigate and edit plugin configurations.

## 📜 Documentation

* [Plugin Development Guide](docs/index.md): every function, with examples
* [Web panel setup](docs/web-panel.md): HTTPS, running without a terminal, Docker

## Planned Features

- [x] ~~Implement lists of nested objects as config option and TUI to support it~~
- [x] ~~Add more Discord features to the engine~~
- [x] ~~Bolster the amount of built-in core plugins~~
- [x] ~~Implement handling modal forms~~
- [x] ~~Implement plugin repo for user-created plugins~~
- [x] ~~Implement ability for lua code to expose custom TUI functionality~~
- [x] ~~Web panel~~
