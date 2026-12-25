use super::state::*;
use super::Handles;
use crate::engine::config::validate;
use crate::types::{AdminCommand, ConfigField, ConfigType, DiscordState};
use crate::web::MIN_PASSWORD;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const PAGE: u16 = 10;

/// Returns `true` if the caller should break the main loop (quit requested).
pub fn handle_key(event: KeyEvent, state: &mut AppState, h: &Handles) -> bool {
    let key = event.code;
    state.notice = None;
    if event.modifiers.contains(KeyModifiers::CONTROL) {
        // Raw mode swallows Ctrl-C, so quit on it ourselves
        return key == KeyCode::Char('c');
    }

    // Whatever is on top gets the key first
    if state.show_help {
        state.show_help = false;
        return false;
    }
    if state.text_box.is_some() {
        text_box_key(key, state, h);
        return false;
    }
    if state.picker.is_some() {
        picker_key(key, state, h);
        return false;
    }
    if let Some(id) = state.confirm_remove.take() {
        if key == KeyCode::Char('y') {
            h.send(AdminCommand::RemovePlugin(id));
        }
        return false;
    }

    match key {
        KeyCode::Char('?') => state.show_help = true,
        KeyCode::Tab => {
            state.focus = match state.focus {
                Focus::Views => Focus::Actions,
                Focus::Actions => Focus::Main,
                Focus::Main => Focus::Views,
            }
        }
        KeyCode::Char(c) if ACTIONS.iter().any(|a| a.0 == c) => return run_action(c, state, h),
        KeyCode::Char(c) if View::ALL.iter().any(|v| v.1 == c) => {
            if let Some(v) = View::ALL.iter().find(|v| v.1 == c) {
                open_view(v.0, state, h);
            }
        }
        _ => match state.focus {
            Focus::Views => match key {
                KeyCode::Enter => {
                    open_view(View::ALL[state.views_cursor].0, state, h);
                    state.focus = Focus::Main;
                }
                KeyCode::Esc => state.focus = Focus::Main,
                _ => move_cursor(key, &mut state.views_cursor, View::ALL.len()),
            },
            Focus::Actions => match key {
                KeyCode::Enter => return run_action(ACTIONS[state.actions_cursor].0, state, h),
                KeyCode::Esc => state.focus = Focus::Main,
                _ => move_cursor(key, &mut state.actions_cursor, ACTIONS.len()),
            },
            Focus::Main => match state.view {
                View::Dashboard => {}
                View::Logs => logs_key(key, state),
                View::Config => config_key(key, state, h),
                View::Plugins => plugins_key(key, state, h),
                View::Web => web_key(key, state, h),
            },
        },
    }
    false
}

pub fn handle_paste(text: &str, state: &mut AppState) {
    // Every text box is one line
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if let Some(tb) = &mut state.text_box {
        tb.text.push_str(&text);
    } else if let Some(p) = &mut state.picker {
        p.filter.push_str(&text);
        p.index = 0;
    }
}

fn move_cursor(key: KeyCode, cursor: &mut usize, len: usize) {
    let last = len.saturating_sub(1);
    *cursor = match key {
        KeyCode::Up => cursor.saturating_sub(1),
        KeyCode::Down => (*cursor + 1).min(last),
        KeyCode::PageUp => cursor.saturating_sub(PAGE.into()),
        KeyCode::PageDown => (*cursor + PAGE as usize).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => *cursor,
    };
}

fn open_view(view: View, state: &mut AppState, h: &Handles) {
    state.view = view;
    state.views_cursor = view.index();
    if view == View::Plugins && state.community_tab {
        fetch_catalog(state, h, false);
    }
}

fn run_action(key: char, state: &mut AppState, h: &Handles) -> bool {
    match key {
        'r' => h.send(AdminCommand::Reload),
        'u' => h.send(AdminCommand::RefreshCache),
        'U' => h.send(AdminCommand::CheckUpdate),
        ':' => {
            open_view(View::Logs, state, h);
            state.focus = Focus::Main;
            state.log_scroll = 0;
            open_text(state, Target::Console, String::new());
        }
        'q' => return true,
        _ => {}
    }
    false
}

fn open_text(state: &mut AppState, target: Target, text: String) {
    state.text_box = Some(TextBox { target, text });
}

// ------------------------------------------------------------------ text box

fn text_box_key(key: KeyCode, state: &mut AppState, h: &Handles) {
    let Some(tb) = &mut state.text_box else { return };
    match key {
        KeyCode::Char(c) => tb.text.push(c),
        KeyCode::Backspace => {
            tb.text.pop();
        }
        KeyCode::Up if tb.target == Target::Console => {
            // Step back through earlier commands
            let current = state.console_history.iter().rposition(|l| *l == tb.text);
            let previous = current.unwrap_or(state.console_history.len()).checked_sub(1);
            if let Some(line) = previous.and_then(|i| state.console_history.get(i)) {
                tb.text = line.clone();
            }
        }
        KeyCode::Esc => {
            if tb.target == Target::LogFilter {
                state.log_filter.clear();
            }
            state.web_enable_after_password = false;
            state.text_box = None;
        }
        KeyCode::Enter => {
            let Some(tb) = state.text_box.take() else { return };
            if let Err(problem) = confirm_text(&tb, state, h) {
                state.notice = Some(problem);
                state.text_box = Some(tb); // keep it open so nothing typed is lost
            }
            return;
        }
        _ => {}
    }
    if let Some(TextBox { target: Target::LogFilter, text }) = &state.text_box {
        state.log_filter = text.clone(); // filter as you type
    }
}

fn confirm_text(tb: &TextBox, state: &mut AppState, h: &Handles) -> Result<(), String> {
    match tb.target {
        Target::Field | Target::ItemField => set_value(tb.target.clone(), tb.text.clone(), state, h),
        Target::LogFilter => Ok(()),
        Target::Console => {
            let line = tb.text.trim();
            if !line.is_empty() {
                state.console_history.retain(|l| l != line);
                state.console_history.push(line.to_string());
                h.send(AdminCommand::RunLua(line.to_string()));
                open_text(state, Target::Console, String::new()); // stay in the console
            }
            Ok(())
        }
        Target::WebPort => {
            let mut config = h.web.config();
            config.port = match tb.text.trim().parse() {
                Ok(port) if port >= 1024 => port,
                _ => return Err("The port must be a number from 1024 to 65535".into()),
            };
            h.send(AdminCommand::ApplyWeb(config, None));
            Ok(())
        }
        Target::WebPassword => {
            if tb.text.chars().count() < MIN_PASSWORD {
                return Err(format!("Use at least {} characters", MIN_PASSWORD));
            }
            let mut config = h.web.config();
            config.enabled |= std::mem::take(&mut state.web_enable_after_password);
            h.send(AdminCommand::ApplyWeb(config, Some(tb.text.clone())));
            Ok(())
        }
    }
}

// -------------------------------------------------------------------- picker

fn picker_key(key: KeyCode, state: &mut AppState, h: &Handles) {
    let Some(p) = &mut state.picker else { return };
    match key {
        KeyCode::Esc => state.picker = None,
        KeyCode::Char(c) => {
            p.filter.push(c);
            p.index = 0;
        }
        KeyCode::Backspace => {
            p.filter.pop();
            p.index = 0;
        }
        KeyCode::Enter => {
            let chosen = p.visible().get(p.index).map(|c| c.value.clone());
            let target = p.target.clone();
            if let Some(value) = chosen {
                state.picker = None;
                state.notice = set_value(target, value, state, h).err();
            }
        }
        _ => {
            let len = p.visible().len();
            move_cursor(key, &mut p.index, len);
        }
    }
}

/// Choices for a dropdown setting, or None if the type isn't a dropdown.
fn choices(kind: ConfigType, enum_options: &[String], discord: &DiscordState) -> Option<(&'static str, Vec<Choice>)> {
    let named = |list: &[(String, String)], mark: &str| -> Vec<Choice> {
        list.iter()
            .map(|(id, name)| Choice { value: id.clone(), label: format!("{}{}", mark, name), color: None })
            .collect()
    };
    let (title, options) = match kind {
        ConfigType::Channel => ("Select Channel", named(&discord.channels, "#")),
        ConfigType::Category => ("Select Category", named(&discord.categories, "")),
        ConfigType::Role => {
            let roles = discord.roles.iter().map(|r| Choice {
                value: r.id.clone(),
                label: format!("@{}", r.name),
                color: (r.color != (0, 0, 0)).then_some(r.color),
            });
            ("Select Role", roles.collect())
        }
        ConfigType::Enum => {
            let options = enum_options.iter().map(|o| Choice { value: o.clone(), label: o.clone(), color: None });
            return Some(("Select Option", options.collect()));
        }
        _ => return None,
    };
    let mut all = vec![Choice { value: String::new(), label: "(not set)".into(), color: None }];
    all.extend(options);
    Some((title, all))
}

/// Open the right editor for a value: dropdown, instant toggle, or text box.
fn edit_value(
    target: Target,
    kind: ConfigType,
    enum_options: &[String],
    current: &str,
    state: &mut AppState,
    h: &Handles,
) {
    let choices = choices(kind, enum_options, &h.admin.discord().lock().unwrap());
    if let Some((title, options)) = choices {
        let index = options.iter().position(|c| c.value == current).unwrap_or(0);
        state.picker = Some(Picker { target, title, options, filter: String::new(), index });
    } else if kind == ConfigType::Boolean {
        let flipped = if current == "true" { "false" } else { "true" };
        state.notice = set_value(target, flipped.into(), state, h).err();
    } else {
        open_text(state, target, current.to_string());
    }
}

fn set_value(target: Target, value: String, state: &mut AppState, h: &Handles) -> Result<(), String> {
    let Some((plugin, field)) = state.config_field(h.admin.registry()) else {
        return Err("That setting no longer exists".into());
    };
    if target == Target::ItemField {
        if let Some(sub) = field.item_schema.get(state.item.cursor) {
            let value = validate(sub.field_type, &sub.enum_options, &value)?;
            state.item.values.insert(sub.key.clone(), value);
        }
    } else {
        let value = validate(field.field_type, &field.enum_options, &value)?;
        h.send(AdminCommand::SaveConfig { plugin, key: field.key, value });
    }
    Ok(())
}

// --------------------------------------------------------------------- views

fn logs_key(key: KeyCode, state: &mut AppState) {
    // Scroll is measured from the bottom, so Up increases it. draw() clamps it.
    state.log_scroll = match key {
        KeyCode::Up => state.log_scroll.saturating_add(1),
        KeyCode::Down => state.log_scroll.saturating_sub(1),
        KeyCode::PageUp => state.log_scroll.saturating_add(PAGE),
        KeyCode::PageDown => state.log_scroll.saturating_sub(PAGE),
        KeyCode::Home => u16::MAX,
        KeyCode::End => 0,
        KeyCode::Char('/') => {
            open_text(state, Target::LogFilter, state.log_filter.clone());
            0
        }
        KeyCode::Esc => {
            state.log_filter.clear();
            0
        }
        _ => state.log_scroll,
    };
}

fn config_key(key: KeyCode, state: &mut AppState, h: &Handles) {
    let registry = h.admin.registry();
    let field = state.config_field(registry);
    match state.config_pane {
        ConfigPane::Plugins => match key {
            KeyCode::Right | KeyCode::Enter if field.is_some() || state.config_plugin(registry).is_some() => {
                state.config_pane = ConfigPane::Fields;
                state.field_index = 0;
            }
            _ => {
                move_cursor(key, &mut state.plugin_index, plugin_names(registry).len());
                state.field_index = 0;
            }
        },
        ConfigPane::Fields => match key {
            KeyCode::Left | KeyCode::Esc => state.config_pane = ConfigPane::Plugins,
            KeyCode::Enter => {
                let Some((_, f)) = field else { return };
                if f.field_type == ConfigType::List {
                    state.config_pane = ConfigPane::List;
                    state.list_index = 0;
                } else {
                    edit_value(Target::Field, f.field_type, &f.enum_options, &f.default_value, state, h);
                }
            }
            _ => {
                let len = state
                    .config_plugin(registry)
                    .and_then(|p| Some(registry.lock().unwrap().get(&p)?.fields.len()))
                    .unwrap_or(0);
                move_cursor(key, &mut state.field_index, len);
            }
        },
        ConfigPane::List => match (key, field) {
            (KeyCode::Left | KeyCode::Esc, _) | (_, None) => state.config_pane = ConfigPane::Fields,
            (key, Some((plugin, f))) => list_key(key, plugin, f, state, h),
        },
        ConfigPane::Item => match (key, field) {
            (KeyCode::Esc, _) | (_, None) => state.config_pane = ConfigPane::List,
            (key, Some((plugin, f))) => item_key(key, plugin, f, state, h),
        },
    }
}

fn list_key(key: KeyCode, plugin: String, field: ConfigField, state: &mut AppState, h: &Handles) {
    let selected = field.list_items.get(state.list_index);
    match key {
        KeyCode::Char('n') => {
            state.item = ItemDraft::default();
            state.config_pane = ConfigPane::Item;
        }
        KeyCode::Enter => {
            if let Some(item) = selected {
                state.item = ItemDraft { index: Some(state.list_index), values: item.clone(), cursor: 0 };
                state.config_pane = ConfigPane::Item;
            }
        }
        KeyCode::Char('d') => {
            if selected.is_some() {
                h.send(AdminCommand::DeleteListItem { plugin, key: field.key, index: state.list_index });
                state.list_index = state.list_index.min(field.list_items.len().saturating_sub(2));
            }
        }
        _ => move_cursor(key, &mut state.list_index, field.list_items.len()),
    }
}

fn item_key(key: KeyCode, plugin: String, field: ConfigField, state: &mut AppState, h: &Handles) {
    match key {
        KeyCode::Enter => {
            if let Some(sub) = field.item_schema.get(state.item.cursor) {
                let current = state.item.values.get(&sub.key).cloned().unwrap_or_default();
                edit_value(Target::ItemField, sub.field_type, &sub.enum_options, &current, state, h);
            }
        }
        KeyCode::Char('s') => {
            let draft = std::mem::take(&mut state.item);
            h.send(match draft.index {
                None => AdminCommand::AppendListItem { plugin, key: field.key, item: draft.values },
                Some(index) => {
                    AdminCommand::UpdateListItem { plugin, key: field.key, index, item: draft.values }
                }
            });
            state.config_pane = ConfigPane::List;
        }
        _ => move_cursor(key, &mut state.item.cursor, field.item_schema.len()),
    }
}

fn fetch_catalog(state: &mut AppState, h: &Handles, force: bool) {
    if !state.catalog_loading && (force || state.catalog.is_empty()) {
        state.catalog_loading = true;
        state.catalog_status = "Fetching…".into();
        h.send(AdminCommand::FetchPluginList);
    }
}

fn plugins_key(key: KeyCode, state: &mut AppState, h: &Handles) {
    match key {
        KeyCode::Left => state.community_tab = false,
        KeyCode::Right => {
            state.community_tab = true;
            fetch_catalog(state, h, false);
        }
        KeyCode::Char('f') if state.community_tab => fetch_catalog(state, h, true),
        KeyCode::Enter if state.community_tab => {
            if let Some(entry) = state.catalog.get(state.catalog_index) {
                if !state.catalog_loading {
                    state.catalog_loading = true;
                    state.catalog_status = format!("Installing {}…", entry.id);
                    h.send(AdminCommand::InstallPlugin(entry.id.clone()));
                }
            }
        }
        _ if state.community_tab => move_cursor(key, &mut state.catalog_index, state.catalog.len()),
        KeyCode::Enter => {
            if let Some(p) = state.installed.get(state.installed_index) {
                h.send(AdminCommand::TogglePlugin(p.id.clone()));
            }
        }
        KeyCode::Char('d') => {
            state.confirm_remove = state.installed.get(state.installed_index).map(|p| p.id.clone());
        }
        _ => move_cursor(key, &mut state.installed_index, state.installed.len()),
    }
}

pub const WEB_ROWS: usize = 4;

fn web_key(key: KeyCode, state: &mut AppState, h: &Handles) {
    if key != KeyCode::Enter {
        return move_cursor(key, &mut state.web_index, WEB_ROWS);
    }
    let mut config = h.web.config();
    match state.web_index {
        0 if !config.enabled && config.password_hash.is_empty() => {
            state.web_enable_after_password = true;
            state.notice = Some("Choose a password for the web panel first".into());
            open_text(state, Target::WebPassword, String::new());
        }
        0 => {
            config.enabled = !config.enabled;
            h.send(AdminCommand::ApplyWeb(config, None));
        }
        1 => {
            config.network = !config.network;
            h.send(AdminCommand::ApplyWeb(config, None));
        }
        2 => open_text(state, Target::WebPort, config.port.to_string()),
        _ => open_text(state, Target::WebPassword, String::new()),
    }
}
