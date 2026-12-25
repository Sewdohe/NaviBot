pub mod config;
mod db;
mod discord;
mod intervals;
mod logging;
mod messaging;
mod perms;
mod plugins;
mod registry;
mod util;
mod widgets;

pub use plugins::{
    list_commands, load_plugins, read_disabled, read_slash_commands, upload_slash_commands,
    write_disabled,
};
pub use widgets::{render_widgets, run_console};

use crate::types::{BotEvent, ConfigRegistry, Error, IntervalRegistry, LogLevel, SharedDiscordState};
use mlua::prelude::*;
use mlua::{LuaOptions, StdLib};
use poise::serenity_prelude as serenity;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc::UnboundedSender;

/// The running Lua VM and its database.
#[derive(Clone)]
pub struct Engine {
    pub lua: Arc<Mutex<Lua>>,
    pub db: Arc<Mutex<Connection>>,
}

/// Build the Lua VM and register the `navi` API. Plugins are not loaded yet.
///
/// `shard` is only needed for the bot's presence; without one (tests, demo mode)
/// `navi.set_status` does nothing.
pub fn init(
    http: &Arc<serenity::Http>,
    shard: Option<serenity::ShardMessenger>,
    db_path: &Path,
    tui_tx: UnboundedSender<BotEvent>,
    config_registry: ConfigRegistry,
    discord_state: SharedDiscordState,
    interval_registry: IntervalRegistry,
) -> Result<Engine, Error> {
    let _ = tui_tx.send(BotEvent::Log(LogLevel::Info, "--- Engine Initialization ---".into()));

    // Shared handle that lets interval tasks acquire Arc<Mutex<Lua>> once init() is done
    let lua_holder: Arc<OnceLock<Arc<Mutex<Lua>>>> = Arc::new(OnceLock::new());

    let libs = StdLib::ALL_SAFE | StdLib::DEBUG;
    let lua = unsafe { Lua::unsafe_new_with(libs, LuaOptions::default()) };

    // DATABASE
    let conn = Connection::open(db_path)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS kv_store (key TEXT PRIMARY KEY, value TEXT)",
        (),
    )?;
    let db = Arc::new(Mutex::new(conn));

    // CREATE 'navi' TABLE
    let navi = lua.create_table()?;
    lua.globals().set("navi", navi.clone())?;

    logging::register(&lua, &navi, tui_tx.clone())?;
    db::register(&lua, &navi, db.clone())?;
    messaging::register(&lua, &navi, http, shard, tui_tx.clone())?;
    discord::register(&lua, &navi, http, tui_tx.clone(), discord_state.clone())?;
    config::register(&lua, &navi, db.clone(), config_registry.clone(), tui_tx.clone())?;
    intervals::register(&lua, &navi, lua_holder.clone(), interval_registry, tui_tx.clone())?;
    registry::register(&lua, &navi)?;
    widgets::register(&lua, &navi)?;
    perms::init(&lua, &navi, db.clone(), config_registry, discord_state, tui_tx)?;

    drop(navi); // VERY IMPORTANT: it borrows `lua`, which moves into the Arc below
    let lua = Arc::new(Mutex::new(lua));
    let _ = lua_holder.set(lua.clone()); // unblocks any interval tasks that have already ticked

    Ok(Engine { lua, db })
}

#[cfg(test)]
pub mod tests;
