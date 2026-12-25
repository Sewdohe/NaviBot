# 🤖 Navi Engine

<img width="1897" height="1000" alt="image" src="https://github.com/user-attachments/assets/21f9acc0-89c0-469f-a7ec-5677df6bccfe" />
<img width="1898" height="998" alt="image" src="https://github.com/user-attachments/assets/bf1bac59-819d-4733-af7e-4d205b4476fa" />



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
* Rust and Cargo installed.
* A Discord Bot Token.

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

[Click here to view the Wiki Page](https://www.divnectar.com/docs/navibot-plugin-development-guide/)

## Planned Features

- [x] ~~Implement lists of nested objects as config option and TUI to support it~~
- [x] ~~Add more Discord features to the engine~~
- [x] ~~Bolster the amount of built-in core plugins~~
- [x] ~~Implement handling modal forms~~
- [x] ~~Implement plugin repo for user-created plugins~~
- [x] ~~Implement ability for lua code to expose custom TUI functionality~~
- [x] ~~Web panel~~
