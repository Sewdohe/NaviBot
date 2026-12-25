//! Everything an operator can do to a running bot.
//!
//! The TUI and the web panel are two front ends for this one type. Methods block
//! (they take the Lua and SQLite locks), so call them from a blocking context.

use crate::engine::{self, config::ListEdit, Engine};
use crate::types::*;
use poise::serenity_prelude as serenity;
use rusqlite::OptionalExtension;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::sync::mpsc::UnboundedSender;

const PLUGIN_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/Sewdohe/navibot-plugins/main/manifest.json";

type Item = HashMap<String, String>;
type Result<T, E = String> = std::result::Result<T, E>;

#[derive(Clone)]
pub struct Admin(Arc<Inner>);

struct Inner {
    plugins_dir: PathBuf,
    engine: OnceLock<Engine>,
    http: OnceLock<Arc<serenity::Http>>,
    registry: ConfigRegistry,
    intervals: IntervalRegistry,
    discord: SharedDiscordState,
    metrics: Arc<Metrics>,
    report: Mutex<LoadReport>,
    commands: Mutex<Vec<CommandInfo>>,
    manifest: Mutex<Vec<PluginEntry>>,
    tx: UnboundedSender<BotEvent>,
}

/// An installed plugin as shown in the web panel.
#[derive(serde::Serialize)]
pub struct InstalledPlugin {
    pub id: String,
    /// loaded, failed, disabled, or pending (on disk but not loaded yet)
    pub state: &'static str,
    pub error: Option<String>,
    pub version: Option<String>,
    pub commands: usize,
    pub has_config: bool,
}

#[derive(serde::Serialize)]
pub struct DbPage {
    pub total: u64,
    pub rows: Vec<(String, String)>,
}

/// Plugin IDs become file names, so only plain names are allowed.
pub fn valid_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Admin {
    pub fn new(
        plugins_dir: PathBuf,
        registry: ConfigRegistry,
        discord: SharedDiscordState,
        tx: UnboundedSender<BotEvent>,
    ) -> Self {
        Self(Arc::new(Inner {
            plugins_dir,
            engine: OnceLock::new(),
            http: OnceLock::new(),
            registry,
            intervals: Default::default(),
            discord,
            metrics: Default::default(),
            report: Default::default(),
            commands: Default::default(),
            manifest: Default::default(),
            tx,
        }))
    }

    pub fn registry(&self) -> &ConfigRegistry { &self.0.registry }
    pub fn intervals(&self) -> &IntervalRegistry { &self.0.intervals }
    pub fn discord(&self) -> &SharedDiscordState { &self.0.discord }
    pub fn metrics(&self) -> &Arc<Metrics> { &self.0.metrics }
    pub fn commands(&self) -> Vec<CommandInfo> { self.0.commands.lock().unwrap().clone() }
    pub fn report(&self) -> LoadReport { self.0.report.lock().unwrap().clone() }
    pub fn ready(&self) -> bool { self.0.engine.get().is_some() }

    /// Hand over the engine once the bot has connected.
    pub fn attach(&self, engine: Engine) {
        let _ = self.0.engine.set(engine);
    }

    /// Allow slash command uploads and cache refreshes. Not called in demo mode.
    pub fn attach_http(&self, http: Arc<serenity::Http>) {
        let _ = self.0.http.set(http);
    }

    pub fn log(&self, level: LogLevel, msg: impl Into<String>) {
        let _ = self.0.tx.send(BotEvent::Log(level, msg.into()));
    }

    fn engine(&self) -> Result<&Engine> {
        self.0.engine.get().ok_or_else(|| "the bot engine isn't running yet".into())
    }

    fn lua(&self) -> Result<MutexGuard<'_, mlua::Lua>> {
        Ok(self.engine()?.lua.lock().unwrap_or_else(|e| e.into_inner()))
    }

    // ---------------------------------------------------------------- plugins

    /// Re-run every plugin, then upload the new slash commands in the background.
    pub fn reload(&self) -> Result<LoadReport> {
        let (report, upload) = {
            let lua = self.lua()?;
            let report = engine::load_plugins(
                &lua,
                &self.0.plugins_dir,
                &self.0.intervals,
                &self.0.registry,
            );
            *self.0.commands.lock().unwrap() =
                engine::list_commands(&lua).map_err(|e| e.to_string())?;
            (report, engine::read_slash_commands(&lua))
        };
        for p in &report.plugins {
            if let PluginState::Failed(e) = &p.state {
                self.log(LogLevel::Error, format!("[{}.lua] failed to load: {}", p.id, e));
            }
        }
        let (level, summary) = report.summary();
        self.log(level, summary);
        *self.0.report.lock().unwrap() = report.clone();

        match (upload, self.0.http.get()) {
            (Err(e), _) => self.log(LogLevel::Error, format!("Couldn't read slash commands: {}", e)),
            (Ok(commands), Some(http)) => {
                let (admin, http) = (self.clone(), http.clone());
                tokio::spawn(async move {
                    match engine::upload_slash_commands(&http, commands).await {
                        Ok(msg) => admin.log(LogLevel::Info, msg),
                        Err(e) => admin.log(LogLevel::Error, format!("Slash command sync failed: {}", e)),
                    }
                });
            }
            (Ok(_), None) => {}
        }
        Ok(report)
    }

    fn plugin_file(&self, id: &str) -> Result<PathBuf> {
        if !valid_plugin_id(id) {
            return Err(format!("invalid plugin name '{}'", id));
        }
        Ok(self.0.plugins_dir.join(format!("{}.lua", id)))
    }

    fn installed_file(&self, id: &str) -> Result<PathBuf> {
        let path = self.plugin_file(id)?;
        if path.is_file() { Ok(path) } else { Err(format!("'{}' isn't installed", id)) }
    }

    pub fn plugins(&self) -> Vec<InstalledPlugin> {
        let report = self.report();
        let commands = self.commands();
        let disabled = engine::read_disabled(&self.0.plugins_dir);
        let versions = read_versions(&self.0.plugins_dir);
        let registry = self.0.registry.lock().unwrap();

        let mut ids: Vec<String> = std::fs::read_dir(&self.0.plugins_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "lua"))
            .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
            .collect();
        ids.sort();

        ids.into_iter()
            .map(|id| {
                let last = report.plugins.iter().find(|p| p.id == id).map(|p| &p.state);
                let (state, error) = match last {
                    _ if disabled.contains(&id) => ("disabled", None),
                    Some(PluginState::Loaded) => ("loaded", None),
                    Some(PluginState::Failed(e)) => ("failed", Some(e.clone())),
                    _ => ("pending", None),
                };
                InstalledPlugin {
                    state,
                    error,
                    version: versions.get(&id).cloned(),
                    commands: commands.iter().filter(|c| c.plugin == id).count(),
                    has_config: registry.contains_key(&id),
                    id,
                }
            })
            .collect()
    }

    /// Switch a plugin on or off and reload.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.installed_file(id)?;
        let mut disabled = engine::read_disabled(&self.0.plugins_dir);
        if enabled { disabled.remove(id); } else { disabled.insert(id.to_string()); }
        self.write_disabled(&disabled)?;
        self.log(LogLevel::Info, format!("{} {}", if enabled { "Enabled" } else { "Disabled" }, id));
        self.reload().map(|_| ())
    }

    pub fn toggle(&self, id: &str) -> Result<()> {
        let disabled = engine::read_disabled(&self.0.plugins_dir).contains(id);
        self.set_enabled(id, disabled)
    }

    fn write_disabled(&self, disabled: &HashSet<String>) -> Result<()> {
        engine::write_disabled(&self.0.plugins_dir, disabled).map_err(|e| e.to_string())
    }

    pub fn plugin_source(&self, id: &str) -> Result<String> {
        std::fs::read_to_string(self.installed_file(id)?).map_err(|e| e.to_string())
    }

    /// Delete a plugin's file. Its saved data stays in the database.
    pub fn remove_plugin(&self, id: &str) -> Result<()> {
        std::fs::remove_file(self.installed_file(id)?).map_err(|e| e.to_string())?;
        let mut versions = read_versions(&self.0.plugins_dir);
        if versions.remove(id).is_some() {
            write_versions(&self.0.plugins_dir, &versions)?;
        }
        let mut disabled = engine::read_disabled(&self.0.plugins_dir);
        if disabled.remove(id) {
            self.write_disabled(&disabled)?;
        }
        self.log(LogLevel::Info, format!("Removed plugin {}", id));
        self.reload().map(|_| ())
    }

    pub async fn fetch_manifest(&self) -> Result<Vec<PluginEntry>> {
        #[derive(serde::Deserialize)]
        struct Manifest { plugins: Vec<PluginEntry> }
        let manifest: Manifest = download(PLUGIN_MANIFEST_URL)
            .await?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        *self.0.manifest.lock().unwrap() = manifest.plugins.clone();
        Ok(manifest.plugins)
    }

    /// Install or update a community plugin. Only IDs from the manifest are
    /// accepted, so callers can never supply their own download URL.
    pub async fn install_plugin(&self, id: &str) -> Result<()> {
        let known = |list: &[PluginEntry]| list.iter().find(|p| p.id == id).cloned();
        let cached = known(&self.0.manifest.lock().unwrap());
        let entry = match cached {
            Some(entry) => entry,
            None => known(&self.fetch_manifest().await?)
                .ok_or_else(|| format!("'{}' isn't in the plugin list", id))?,
        };
        let path = self.plugin_file(&entry.id)?;
        let code = download(&entry.url).await?.text().await.map_err(|e| e.to_string())?;

        // Compile without running: catches error pages and truncated downloads
        self.lua()?
            .load(&code)
            .set_name(format!("plugins/{}.lua", id))
            .into_function()
            .map_err(|e| format!("download isn't valid Lua: {}", e))?;

        let tmp = path.with_extension("lua.part");
        std::fs::write(&tmp, code)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| e.to_string())?;

        let mut versions = read_versions(&self.0.plugins_dir);
        versions.insert(entry.id.clone(), entry.version.clone());
        write_versions(&self.0.plugins_dir, &versions)?;
        self.log(LogLevel::Info, format!("Installed {} v{}", entry.id, entry.version));
        Ok(())
    }

    // ---------------------------------------------------------------- config

    pub fn save_config(&self, plugin: &str, key: &str, value: &str) -> Result<()> {
        engine::config::save(&self.engine()?.db, &self.0.registry, plugin, key, value)?;
        self.log(LogLevel::Info, format!("Saved config: {}.{}", plugin, key));
        Ok(())
    }

    pub fn edit_list(&self, plugin: &str, key: &str, edit: ListEdit, expected: Option<&Item>) -> Result<()> {
        let verb = match &edit {
            ListEdit::Append(_) => "added to",
            ListEdit::Update(..) => "updated in",
            ListEdit::Delete(_) => "deleted from",
        };
        engine::config::edit_list(&self.engine()?.db, &self.0.registry, plugin, key, edit, expected)?;
        self.log(LogLevel::Info, format!("List item {} {}.{}", verb, plugin, key));
        Ok(())
    }

    // ---------------------------------------------------------------- lua

    pub fn widgets(&self) -> Result<Vec<WidgetView>> {
        engine::render_widgets(&*self.lua()?).map_err(|e| e.to_string())
    }

    pub fn console(&self, code: &str) -> Result<String> {
        engine::run_console(&*self.lua()?, code)
    }

    // ---------------------------------------------------------------- database

    pub fn db_page(&self, search: &str, offset: u32, limit: u32) -> Result<DbPage> {
        const MATCH: &str = "FROM kv_store WHERE ?1 = '' OR instr(lower(key), lower(?1)) OR instr(lower(value), lower(?1))";
        let conn = self.engine()?.db.lock().unwrap();
        let run = || -> rusqlite::Result<DbPage> {
            let total = conn.query_row(&format!("SELECT COUNT(*) {MATCH}"), [search], |r| r.get(0))?;
            let rows = conn
                .prepare(&format!("SELECT key, COALESCE(value, '') {MATCH} ORDER BY key LIMIT ?2 OFFSET ?3"))?
                .query_map((search, limit, offset), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(DbPage { total, rows })
        };
        run().map_err(|e| e.to_string())
    }

    /// Change or delete (`None`) an existing key. `config:` keys are off limits:
    /// they are cached and validated by the config editor.
    pub fn db_write(&self, key: &str, value: Option<&str>) -> Result<()> {
        if key.starts_with("config:") {
            return Err("use the Config view to change settings".into());
        }
        let conn = self.engine()?.db.lock().unwrap();
        let exists = conn
            .query_row("SELECT 1 FROM kv_store WHERE key = ?1", [key], |_| Ok(()))
            .optional()
            .map_err(|e| e.to_string())?
            .is_some();
        if !exists {
            return Err(format!("no such key: {}", key));
        }
        match value {
            Some(v) => conn.execute("UPDATE kv_store SET value = ?2 WHERE key = ?1", (key, v)),
            None => conn.execute("DELETE FROM kv_store WHERE key = ?1", [key]),
        }
        .map_err(|e| e.to_string())?;
        drop(conn);
        self.log(LogLevel::Info, format!("Database: {} {}", if value.is_some() { "edited" } else { "deleted" }, key));
        Ok(())
    }

    /// A consistent copy of the database, safe to take while the bot is running.
    pub fn backup(&self) -> Result<Vec<u8>> {
        let dir = std::env::temp_dir().join(format!("navi-backup-{}-{}", std::process::id(), rand_id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join("navi.db");
        let result = self
            .engine()?
            .db
            .lock()
            .unwrap()
            .execute("VACUUM INTO ?1", [file.to_string_lossy()])
            .map_err(|e| e.to_string())
            .and_then(|_| std::fs::read(&file).map_err(|e| e.to_string()));
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    // ---------------------------------------------------------------- discord

    /// Re-fetch channels, roles and members from Discord.
    pub async fn refresh_cache(&self) -> Result<()> {
        let http = self.0.http.get().ok_or("not connected to Discord")?;
        let guilds = http.get_guilds(None, None).await.map_err(|e| e.to_string())?;
        let (mut channels, mut roles, mut members) = (Vec::new(), Vec::new(), Vec::new());
        for guild in guilds {
            channels.extend(guild.id.channels(http).await.map_err(|e| e.to_string())?.into_values());
            roles.extend(guild.id.roles(http).await.map_err(|e| e.to_string())?.into_values());
            let mut after = None;
            loop {
                const PAGE: u64 = 1000;
                let page = guild.id.members(http, Some(PAGE), after).await.map_err(|e| e.to_string())?;
                after = page.last().map(|m| m.user.id);
                let last_page = (page.len() as u64) < PAGE;
                members.extend(page);
                if last_page {
                    break;
                }
            }
        }
        let summary = {
            let mut state = self.0.discord.lock().unwrap();
            state.member_roles.clear();
            for member in &members {
                state.set_member(member);
            }
            state.set_channels_and_roles(channels.iter(), roles.iter())
        };
        self.log(LogLevel::Info, summary);
        Ok(())
    }
}

fn rand_id() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default()
}

async fn download(url: &str) -> Result<reqwest::Response> {
    reqwest::Client::builder()
        .user_agent(concat!("NaviBot/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())
}

// Installed versions of community plugins: { "plugin_id": "1.0.0" }

pub fn read_versions(dir: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(dir.join(".versions.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_versions(dir: &Path, versions: &HashMap<String, String>) -> Result<()> {
    let json = serde_json::to_string_pretty(versions).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(".versions.json"), json).map_err(|e| e.to_string())
}
