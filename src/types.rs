use mlua::Lua;
use poise::serenity_prelude as serenity;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use tokio::sync::mpsc::UnboundedSender;

// Permission levels (hardcoded; owner is auto from guild.owner_id)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermLevel {
    User = 0,
    Helper = 1,
    Moderator = 2,
    Admin = 3,
    Owner = 4,
}

impl PermLevel {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "user" => Some(Self::User),
            "helper" => Some(Self::Helper),
            "moderator" => Some(Self::Moderator),
            "admin" => Some(Self::Admin),
            "owner" => Some(Self::Owner),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Helper => "helper",
            Self::Moderator => "moderator",
            Self::Admin => "admin",
            Self::Owner => "owner",
        }
    }
}

// Log levels for structured TUI output
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

// A plugin entry from the community manifest
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub tags: Vec<String>,
    pub url: String,
}

// Events: Bot -> TUI
// "Hey TUI, this just happened"
#[derive(Debug)]
pub enum BotEvent {
    Log(LogLevel, String),
    PluginList(Vec<PluginEntry>),
    PluginInstalled(String),
    PluginError(String),
    Widgets(Vec<WidgetView>),
}

// Commands: TUI -> Bot
// "Hey Bot, do this!"
#[derive(Debug)]
pub enum AdminCommand {
    Shutdown,
    Reload,
    RefreshCache,
    CheckUpdate,
    RenderWidgets,
    /// Run a line of Lua typed into the TUI console
    RunLua(String),
    /// Save the web panel settings and (re)start or stop it
    /// (the second value is a new password, if one was typed)
    ApplyWeb(crate::web::WebConfig, Option<String>),
    RemovePlugin(String),
    TogglePlugin(String),
    SaveConfig {
        plugin: String,
        key: String,
        value: String,
    },
    AppendListItem {
        plugin: String,
        key: String,
        item: HashMap<String, String>,
    },
    UpdateListItem {
        plugin: String,
        key: String,
        index: usize,
        item: HashMap<String, String>,
    },
    DeleteListItem {
        plugin: String,
        key: String,
        index: usize,
    },
    FetchPluginList,
    InstallPlugin(String),
}

// ------------------------------------------------------------------
// 1. Core Types
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Context<'a> = poise::Context<'a, Data, Error>;

// The "Context" Object
// In Poise, every command gets a "Context" passed to it.
// This Context holds "Data" (your custom state) and "Error" (what happens if it fails).
pub struct Data {
    pub lua: Arc<Mutex<Lua>>,
    pub tui_tx: UnboundedSender<BotEvent>,
    pub discord_state: SharedDiscordState,
    pub metrics: Arc<Metrics>,
    pub admin: crate::admin::Admin,
}

impl Data {
    /// Lock the Lua VM. A panic in one handler must not take every later event
    /// down with it, so a poisoned lock is recovered instead of propagated.
    pub fn lua(&self) -> MutexGuard<'_, Lua> {
        self.lua.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// Configuration Types
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigType {
    String,
    Number,
    Boolean,
    Channel,
    Role,
    Category,
    List,
    Enum,
}

// Schema for a sub-field within a List config item
#[derive(Clone, Debug, serde::Serialize)]
pub struct ConfigItemSchema {
    pub key: String,
    pub name: String,
    pub field_type: ConfigType, // Any type except List (no nesting)
    pub enum_options: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DiscordRole {
    pub id: String,
    pub name: String,
    pub color: (u8, u8, u8), // (R, G, B) tuple for Ratatui
}

pub type SharedDiscordState = Arc<Mutex<DiscordState>>;

#[derive(Clone, Debug, Default)]
pub struct DiscordState {
    pub channels: Vec<(String, String)>, // Stores (Channel_ID, Channel_Name)
    pub categories: Vec<(String, String)>,
    pub roles: Vec<DiscordRole>,
    pub guild_owners: HashMap<String, String>, // guild_id -> owner_user_id
    pub guilds: HashMap<String, GuildInfo>,
    pub usernames: HashMap<String, String>, // user_id -> name, for display only
    pub member_roles: HashMap<String, Vec<String>>, // user_id -> role_ids
    pub connected: bool,
    pub bot_name: String,
}

impl LogLevel {
    pub fn tag(self) -> &'static str {
        match self {
            LogLevel::Info => "[I]",
            LogLevel::Warn => "[W]",
            LogLevel::Error => "[E]",
        }
    }
}

impl DiscordState {
    pub fn set_member(&mut self, member: &serenity::Member) {
        let id = member.user.id.to_string();
        self.usernames.insert(id.clone(), member.user.name.clone());
        self.member_roles.insert(id, member.roles.iter().map(|r| r.to_string()).collect());
    }

    /// How many members hold each role: role_id -> count.
    pub fn role_counts(&self) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for role in self.member_roles.values().flatten() {
            *counts.entry(role.clone()).or_default() += 1;
        }
        counts
    }

    /// Replace the channel/category/role lists. Returns a line for the log.
    pub fn set_channels_and_roles<'a>(
        &mut self,
        channels: impl Iterator<Item = &'a serenity::GuildChannel>,
        roles: impl Iterator<Item = &'a serenity::Role>,
    ) -> String {
        self.channels.clear();
        self.categories.clear();
        for c in channels {
            let entry = (c.id.to_string(), c.name.clone());
            match c.kind {
                serenity::ChannelType::Text | serenity::ChannelType::News => self.channels.push(entry),
                serenity::ChannelType::Category => self.categories.push(entry),
                _ => {}
            }
        }
        self.roles = roles
            .map(|r| DiscordRole { id: r.id.to_string(), name: r.name.clone(), color: r.colour.tuple() })
            .collect();
        self.channels.sort_by(|a, b| a.1.cmp(&b.1));
        self.categories.sort_by(|a, b| a.1.cmp(&b.1));
        self.roles.sort_by(|a, b| a.name.cmp(&b.name));
        format!(
            "Cached {} channels, {} categories, {} roles.",
            self.channels.len(), self.categories.len(), self.roles.len()
        )
    }
}

// A single setting for a plugin
#[derive(Clone, Debug, serde::Serialize)]
pub struct ConfigField {
    pub key: String,            // e.g., "channel_id"
    pub name: String,           // e.g., "Welcome Channel"
    pub description: String,    // e.g., "The ID of the channel to send welcome messages in"
    pub field_type: ConfigType, // e.g., ConfigType::String
    pub default_value: String,  // e.g., "" (unused for List fields)
    pub item_schema: Vec<ConfigItemSchema>,          // for List fields: sub-field definitions
    pub list_items: Vec<HashMap<String, String>>,    // for List fields: current items (in-memory)
    pub enum_options: Vec<String>,                   // non-empty only when field_type == Enum
}

// The full schema for a single plugin
#[derive(Clone, Debug, serde::Serialize)]
pub struct PluginSchema {
    pub fields: Vec<ConfigField>,
}

// The Shared Registry (Thread-safe map of all plugin schemas)
pub type ConfigRegistry = Arc<Mutex<HashMap<String, PluginSchema>>>;

// Registry of active interval tasks; each entry maps an interval ID to its cancel sender
pub type IntervalRegistry = Arc<Mutex<HashMap<u64, tokio::sync::watch::Sender<bool>>>>;

#[derive(Clone, Debug, serde::Serialize)]
pub struct GuildInfo {
    pub name: String,
    pub members: u64,
}

// ------------------------------------------------------------------
// Plugin status

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "state", content = "error", rename_all = "lowercase")]
pub enum PluginState {
    Loaded,
    Failed(String),
    Disabled,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PluginStatus {
    pub id: String,
    #[serde(flatten)]
    pub state: PluginState,
}

/// What happened the last time plugins were (re)loaded.
#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    pub plugins: Vec<PluginStatus>,
    pub problem: Option<String>,
}

impl LoadReport {
    fn count(&self, want: fn(&PluginState) -> bool) -> usize {
        self.plugins.iter().filter(|p| want(&p.state)).count()
    }

    pub fn summary(&self) -> (LogLevel, String) {
        if let Some(problem) = &self.problem {
            return (LogLevel::Error, problem.clone());
        }
        let loaded = self.count(|s| *s == PluginState::Loaded);
        let failed = self.count(|s| matches!(s, PluginState::Failed(_)));
        let disabled = self.count(|s| *s == PluginState::Disabled);
        let mut msg = format!("Loaded {} plugins.", loaded);
        if disabled > 0 {
            msg.push_str(&format!(" {} disabled.", disabled));
        }
        if failed > 0 {
            msg.push_str(&format!(" {} failed.", failed));
        }
        let level = if failed > 0 { LogLevel::Warn } else { LogLevel::Info };
        (level, msg)
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CommandInfo {
    pub plugin: String,
    pub usage: String,
    pub description: String,
    pub options: Vec<CommandOption>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CommandOption {
    pub name: String,
    pub description: String,
    pub kind: String,
    pub required: bool,
}

// ------------------------------------------------------------------
// Widgets: dashboard panels drawn by plugins (navi.register_widget)

#[derive(Clone, Debug, serde::Serialize)]
pub struct WidgetView {
    pub id: String,
    pub plugin: String,
    pub title: String,
    pub blocks: Vec<WidgetBlock>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WidgetBlock {
    Stat { label: String, value: String },
    Text { text: String },
    Bar { label: String, value: f64, max: f64 },
    Table { columns: Vec<String>, rows: Vec<Vec<String>> },
}

// ------------------------------------------------------------------
// Activity metrics

pub const METRIC_MINUTES: usize = 60;

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Activity {
    pub messages: u64,
    pub commands: u64,
}

/// Counts since startup plus one bucket per minute for the last hour.
pub struct Metrics {
    started: Instant,
    inner: Mutex<MetricsInner>,
}

#[derive(Default)]
struct MetricsInner {
    total: Activity,
    buckets: VecDeque<(u64, Activity)>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self { started: Instant::now(), inner: Mutex::default() }
    }
}

impl Metrics {
    pub fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    fn bump(&self, apply: fn(&mut Activity)) {
        let minute = self.uptime_secs() / 60;
        let mut inner = self.inner.lock().unwrap();
        apply(&mut inner.total);
        if inner.buckets.back().map(|b| b.0) != Some(minute) {
            inner.buckets.push_back((minute, Activity::default()));
            if inner.buckets.len() > METRIC_MINUTES {
                inner.buckets.pop_front();
            }
        }
        apply(&mut inner.buckets.back_mut().unwrap().1);
    }

    pub fn message(&self) {
        self.bump(|a| a.messages += 1);
    }

    pub fn command(&self) {
        self.bump(|a| a.commands += 1);
    }

    pub fn total(&self) -> Activity {
        self.inner.lock().unwrap().total
    }

    /// Oldest first, always METRIC_MINUTES long; minutes with no activity are zero.
    pub fn history(&self) -> Vec<Activity> {
        let now = self.uptime_secs() / 60;
        let inner = self.inner.lock().unwrap();
        let mut out = vec![Activity::default(); METRIC_MINUTES];
        for (minute, activity) in &inner.buckets {
            let age = (now - minute) as usize;
            if age < METRIC_MINUTES {
                out[METRIC_MINUTES - 1 - age] = *activity;
            }
        }
        out
    }
}
