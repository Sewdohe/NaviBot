use crate::admin::InstalledPlugin;
use crate::types::{BotEvent, ConfigField, ConfigRegistry, LogLevel, PluginEntry, WidgetView};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Dashboard,
    Logs,
    Config,
    Plugins,
    Web,
}

impl View {
    pub const ALL: [(View, char, &'static str); 5] = [
        (View::Dashboard, 'h', "Home"),
        (View::Logs, 'l', "Logs"),
        (View::Config, 'c', "Config"),
        (View::Plugins, 'p', "Plugins"),
        (View::Web, 'w', "Web Panel"),
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|v| v.0 == self).unwrap_or(0)
    }
}

/// Sidebar actions with their hotkeys.
pub const ACTIONS: [(char, &str); 5] =
    [('r', "Reload"), ('u', "Refresh"), ('U', "Update"), (':', "Lua Console"), ('q', "Quit")];

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Main,
    Views,
    Actions,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConfigPane {
    Plugins,
    Fields,
    List,
    Item,
}

/// What a text box or picker writes to when confirmed.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    Field,
    ItemField,
    LogFilter,
    Console,
    WebPort,
    WebPassword,
}

pub struct TextBox {
    pub target: Target,
    pub text: String,
}

pub struct Picker {
    pub target: Target,
    pub title: &'static str,
    pub options: Vec<Choice>,
    pub filter: String,
    pub index: usize,
}

#[derive(Clone)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub color: Option<(u8, u8, u8)>,
}

impl Picker {
    pub fn visible(&self) -> Vec<&Choice> {
        let want = self.filter.to_lowercase();
        self.options.iter().filter(|c| c.label.to_lowercase().contains(&want)).collect()
    }
}

/// The item open in the list item editor.
#[derive(Default)]
pub struct ItemDraft {
    /// None while adding a new item
    pub index: Option<usize>,
    pub values: HashMap<String, String>,
    pub cursor: usize,
}

pub struct AppState {
    pub view: View,
    pub focus: Focus,
    pub views_cursor: usize,
    pub actions_cursor: usize,
    pub show_help: bool,
    pub text_box: Option<TextBox>,
    pub picker: Option<Picker>,
    /// Plugin waiting for a "really remove?" answer
    pub confirm_remove: Option<String>,
    /// Shown on the bottom line until the next key press
    pub notice: Option<String>,

    pub logs: Vec<(LogLevel, String)>,
    pub log_filter: String,
    /// Lines scrolled up from the newest; 0 follows the log
    pub log_scroll: u16,
    pub console_history: Vec<String>,

    pub config_pane: ConfigPane,
    pub plugin_index: usize,
    pub field_index: usize,
    pub list_index: usize,
    pub item: ItemDraft,

    pub community_tab: bool,
    pub installed: Vec<InstalledPlugin>,
    pub installed_index: usize,
    pub catalog: Vec<PluginEntry>,
    pub catalog_index: usize,
    pub catalog_loading: bool,
    pub catalog_status: String,

    pub widgets: Vec<WidgetView>,
    pub web_index: usize,
    /// Turn the web panel on once the password being typed is saved
    pub web_enable_after_password: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            view: View::Logs,
            focus: Focus::Main,
            views_cursor: View::Logs.index(),
            actions_cursor: 0,
            show_help: false,
            text_box: None,
            picker: None,
            confirm_remove: None,
            notice: None,
            logs: Vec::new(),
            log_filter: String::new(),
            log_scroll: 0,
            console_history: Vec::new(),
            config_pane: ConfigPane::Plugins,
            plugin_index: 0,
            field_index: 0,
            list_index: 0,
            item: ItemDraft::default(),
            community_tab: false,
            installed: Vec::new(),
            installed_index: 0,
            catalog: Vec::new(),
            catalog_index: 0,
            catalog_loading: false,
            catalog_status: String::new(),
            widgets: Vec::new(),
            web_index: 0,
            web_enable_after_password: false,
        }
    }
}

impl AppState {
    pub fn apply(&mut self, event: BotEvent) {
        match event {
            BotEvent::Log(level, text) => self.logs.push((level, text)),
            BotEvent::Widgets(widgets) => self.widgets = widgets,
            BotEvent::PluginList(entries) => {
                self.catalog_status = format!("{} plugins available", entries.len());
                self.catalog = entries;
                self.catalog_loading = false;
            }
            BotEvent::PluginInstalled(id) => {
                self.catalog_status = format!("✓ {} installed and loaded", id);
                self.catalog_loading = false;
            }
            BotEvent::PluginError(error) => {
                self.logs.push((LogLevel::Error, error.clone()));
                self.catalog_status = error;
                self.catalog_loading = false;
            }
        }
    }

    /// Name of the plugin selected in the Config view.
    pub fn config_plugin(&self, registry: &ConfigRegistry) -> Option<String> {
        plugin_names(registry).get(self.plugin_index).cloned()
    }

    /// The selected setting and the plugin it belongs to.
    pub fn config_field(&self, registry: &ConfigRegistry) -> Option<(String, ConfigField)> {
        let plugin = self.config_plugin(registry)?;
        let field = registry.lock().unwrap().get(&plugin)?.fields.get(self.field_index)?.clone();
        Some((plugin, field))
    }
}

pub fn plugin_names(registry: &ConfigRegistry) -> Vec<String> {
    let mut names: Vec<String> = registry.lock().unwrap().keys().cloned().collect();
    names.sort();
    names
}
