use super::input::WEB_ROWS;
use super::state::*;
use super::Handles;
use crate::types::{ConfigType, DiscordState, LogLevel, PluginState, WidgetBlock, WidgetView};
use crate::web::WebStatus;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Sparkline, Wrap},
    Frame,
};

const HIGHLIGHT: Style = Style::new().fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD);
const HINT: Style = Style::new().fg(Color::DarkGray);

pub fn draw(f: &mut Frame, state: &mut AppState, h: &Handles) {
    let [header, body, footer] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0), Constraint::Length(1)]).areas(f.area());
    let [sidebar, content] = Layout::horizontal([Constraint::Length(20), Constraint::Min(0)]).areas(body);

    draw_header(f, header, h);
    draw_sidebar(f, state, sidebar);
    match state.view {
        View::Dashboard => draw_dashboard(f, state, content, h),
        View::Logs => draw_logs(f, state, content),
        View::Config => draw_config(f, state, content, h),
        View::Plugins => draw_plugins(f, state, content),
        View::Web => draw_web(f, state, content, h),
    }
    draw_footer(f, state, footer);

    if let Some(picker) = &state.picker {
        draw_picker(f, picker, content);
    }
    if state.show_help {
        draw_help(f, body);
    }
}

fn panel(title: impl Into<String>, focused: bool) -> Block<'static> {
    let color = if focused { Color::Green } else { Color::DarkGray };
    Block::bordered().title(format!(" {} ", title.into())).border_style(color)
}

fn popup(area: Rect, width: u16, height: u16) -> Rect {
    let (w, h) = (width.min(area.width), height.min(area.height));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn duration(secs: u64) -> String {
    match (secs / 86400, secs / 3600 % 24, secs / 60 % 60) {
        (0, 0, m) => format!("{}m", m),
        (0, h, m) => format!("{}h {}m", h, m),
        (d, h, _) => format!("{}d {}h", d, h),
    }
}

fn draw_header(f: &mut Frame, area: Rect, h: &Handles) {
    let discord = h.admin.discord().lock().unwrap();
    let (dot, label) = if discord.connected {
        (Color::Green, format!("Online as {}", discord.bot_name))
    } else {
        (Color::Red, "Not connected".to_string())
    };
    let mut spans = vec![
        Span::styled(
            concat!(" 🤖 Navi Engine v", env!("CARGO_PKG_VERSION"), " "),
            Style::new().fg(Color::Black).bg(Color::Cyan).bold(),
        ),
        " ● ".fg(dot),
        label.fg(dot),
        format!("  up {}", duration(h.admin.metrics().uptime_secs())).fg(Color::DarkGray),
    ];
    drop(discord);
    if let WebStatus::Running(url) = h.web.status() {
        spans.push(format!("  🌐 {}", url).fg(Color::Blue));
    }
    f.render_widget(Line::from(spans), area);
}

fn draw_sidebar(f: &mut Frame, state: &AppState, area: Rect) {
    let [views, actions] =
        Layout::vertical([Constraint::Length(View::ALL.len() as u16 + 2), Constraint::Min(0)]).areas(area);
    let row = |key: char, label: &str, cursor: bool, active: bool| {
        let (mark, style) = match (cursor, active) {
            (true, _) => (">", Style::new().fg(Color::Black).bg(Color::Green).bold()),
            (_, true) => ("●", Style::new().fg(Color::Cyan).bold()),
            _ => (" ", Style::new()),
        };
        let key = Span::styled(format!(" {}", key), if cursor { style } else { HINT });
        ListItem::new(Line::from(vec![format!("{} {:<13}", mark, label).into(), key])).style(style)
    };

    let focused = state.focus == Focus::Views;
    let items = View::ALL.iter().enumerate().map(|(i, (view, key, label))| {
        row(*key, label, focused && i == state.views_cursor, *view == state.view)
    });
    f.render_widget(List::new(items).block(panel("Views", focused)), views);

    let focused = state.focus == Focus::Actions;
    let items = ACTIONS
        .iter()
        .enumerate()
        .map(|(i, (key, label))| row(*key, label, focused && i == state.actions_cursor, false));
    f.render_widget(List::new(items).block(panel("Actions", focused)), actions);
}

fn draw_footer(f: &mut Frame, state: &AppState, area: Rect) {
    if let Some(notice) = &state.notice {
        return f.render_widget(Line::from(format!(" {}", notice)).yellow(), area);
    }
    if let Some(id) = &state.confirm_remove {
        let ask = format!(" Delete plugins/{}.lua? Its saved data is kept.  y=delete  any other key=cancel", id);
        return f.render_widget(Line::from(ask).red(), area);
    }
    let hint = if let Some(tb) = &state.text_box {
        match tb.target {
            Target::LogFilter => "Enter=keep filter  Esc=clear",
            Target::Console => "Enter=run  ↑=previous  Esc=close",
            _ => "Enter=save  Esc=cancel",
        }
    } else if state.picker.is_some() {
        "type to search  ↑↓=move  Enter=choose  Esc=cancel"
    } else if state.focus != Focus::Main {
        "↑↓=move  Enter=open  Tab=next panel  Esc=back"
    } else {
        match (state.view, state.config_pane) {
            (View::Dashboard, _) => "Tab=menu  ?=help",
            (View::Logs, _) => "↑↓=scroll  End=newest  /=filter  :=Lua console  ?=help",
            (View::Config, ConfigPane::Plugins) => "↑↓=move  Enter=open  ?=help",
            (View::Config, ConfigPane::Fields) => "↑↓=move  Enter=edit  Esc=back",
            (View::Config, ConfigPane::List) => "n=add  Enter=edit  d=delete  Esc=back",
            (View::Config, ConfigPane::Item) => "↑↓=move  Enter=edit  s=save  Esc=cancel",
            (View::Plugins, _) if state.community_tab => "↑↓=move  Enter=install/update  f=refresh list  ←=installed",
            (View::Plugins, _) => "↑↓=move  Enter=turn on/off  d=delete  →=community plugins",
            (View::Web, _) => "↑↓=move  Enter=change  ?=help",
        }
    };
    f.render_widget(Line::styled(format!(" {}", hint), HINT), area);
}

// ---------------------------------------------------------------------- logs

fn log_line<'a>(level: LogLevel, msg: &'a str) -> Line<'a> {
    let style = Style::new().fg(match level {
        LogLevel::Error => Color::Red,
        LogLevel::Warn => Color::Yellow,
        LogLevel::Info => Color::Cyan,
    });
    let mut spans = vec![Span::styled(level.tag(), style), " ".into()];
    // Highlight a leading "[plugin.lua]" tag
    match msg.strip_prefix('[').and_then(|m| m.split_once(']')) {
        Some((tag, rest)) => {
            spans.push(format!("[{}]", tag).magenta());
            spans.push(Span::styled(rest, style));
        }
        None => spans.push(Span::styled(msg, style)),
    }
    Line::from(spans)
}

fn draw_logs(f: &mut Frame, state: &mut AppState, area: Rect) {
    let input = state.text_box.as_ref().filter(|t| matches!(t.target, Target::Console | Target::LogFilter));
    let [log_area, input_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(input.is_some() as u16)]).areas(area);

    let want = state.log_filter.to_lowercase();
    let lines: Vec<Line> = state
        .logs
        .iter()
        .filter(|(_, msg)| msg.to_lowercase().contains(&want))
        .flat_map(|(level, msg)| {
            // Lua errors span several lines
            let mut rest = msg.lines();
            let first = log_line(*level, rest.next().unwrap_or_default());
            std::iter::once(first).chain(rest.map(|l| Line::from(format!("    {}", l.trim())).dark_gray()))
        })
        .collect();
    let title = if want.is_empty() { "Navi Logs".into() } else { format!("Navi Logs matching '{}'", want) };
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });

    let block = panel(title, state.focus == Focus::Main);
    let inner = block.inner(log_area);
    let overflow = (text.line_count(inner.width) as u16).saturating_sub(inner.height);
    state.log_scroll = state.log_scroll.min(overflow);
    f.render_widget(text.scroll((overflow - state.log_scroll, 0)).block(block), log_area);

    if let Some(tb) = input {
        let prompt = if tb.target == Target::Console { "lua>" } else { "filter:" };
        f.render_widget(Line::from(format!("{} {}_", prompt, tb.text)).yellow(), input_area);
    }
}

// ----------------------------------------------------------------- dashboard

fn draw_dashboard(f: &mut Frame, state: &AppState, area: Rect, h: &Handles) {
    let [top, chart, rest] =
        Layout::vertical([Constraint::Length(5), Constraint::Length(6), Constraint::Min(0)]).areas(area);

    let report = h.admin.report();
    let total = h.admin.metrics().total();
    let (guilds, bot_ready) = {
        let discord = h.admin.discord().lock().unwrap();
        let names: Vec<String> =
            discord.guilds.values().map(|g| format!("{} ({} members)", g.name, g.members)).collect();
        (names.join(", "), h.admin.ready())
    };
    let failed: Vec<&str> = report
        .plugins
        .iter()
        .filter(|p| matches!(p.state, PluginState::Failed(_)))
        .map(|p| p.id.as_str())
        .collect();
    let label = |s: &'static str| Span::styled(format!(" {:<10}", s), Color::Yellow);
    let plugins = if !bot_ready {
        "waiting for the bot to connect".dark_gray()
    } else if failed.is_empty() {
        report.summary().1.green()
    } else {
        format!("{} Failed: {}", report.summary().1, failed.join(", ")).red()
    };
    let lines = vec![
        Line::from(vec![label("Server"), if guilds.is_empty() { "-".into() } else { guilds.into() }]),
        Line::from(vec![label("Plugins"), plugins]),
        Line::from(vec![
            label("Activity"),
            format!("{} messages, {} commands since start", total.messages, total.commands).into(),
        ]),
    ];
    f.render_widget(Paragraph::new(lines).block(panel("Status", false)), top);

    let history: Vec<u64> = h.admin.metrics().history().iter().map(|a| a.messages).collect();
    let peak = history.iter().max().copied().unwrap_or(0);
    let block = panel(format!("Messages per minute, last hour (peak {})", peak), false);
    let width = block.inner(chart).width as usize;
    // Stretch the 60 minutes over the panel so the newest is at the right edge
    let bars: Vec<u64> = (0..width).map(|x| history[x * history.len() / width.max(1)]).collect();
    f.render_widget(Sparkline::default().data(&bars).style(Color::Cyan).block(block), chart);

    if state.widgets.is_empty() {
        let text = "\n No plugin widgets yet. Plugins add them with navi.register_widget.";
        return f.render_widget(Paragraph::new(text).style(HINT).block(panel("Widgets", false)), rest);
    }
    draw_widgets(f, &state.widgets, rest);
}

fn widget_lines(widget: &WidgetView, width: usize) -> Vec<Line<'static>> {
    if let Some(error) = &widget.error {
        return vec![Line::from(format!(" {}", error)).red()];
    }
    let mut lines = Vec::new();
    for block in &widget.blocks {
        match block {
            WidgetBlock::Stat { label, value } => {
                let gap = width.saturating_sub(label.chars().count() + value.chars().count() + 2);
                lines.push(Line::from(vec![
                    format!(" {}{}", label, " ".repeat(gap)).into(),
                    value.clone().cyan().bold(),
                ]));
            }
            WidgetBlock::Text { text } => lines.extend(text.lines().map(|l| Line::from(format!(" {}", l)))),
            WidgetBlock::Bar { label, value, max } => {
                let size = width.saturating_sub(24).clamp(4, 40);
                let share = if *max > 0.0 { (value / max).clamp(0.0, 1.0) } else { 0.0 };
                let full = (share * size as f64).round() as usize;
                lines.push(Line::from(vec![
                    format!(" {:<14.14} ", label).into(),
                    "█".repeat(full).cyan(),
                    "░".repeat(size - full).dark_gray(),
                    format!(" {}", value).into(),
                ]));
            }
            WidgetBlock::Table { columns, rows } => {
                let col = |i: usize| {
                    let cells = rows.iter().filter_map(|r| r.get(i)).chain(columns.get(i));
                    cells.map(|c| c.chars().count()).max().unwrap_or(0)
                };
                let widths: Vec<usize> = (0..columns.len()).map(col).collect();
                let join = |cells: &[String]| -> String {
                    let padded = cells.iter().zip(&widths).map(|(c, w)| format!("{:<w$}", c, w = *w));
                    format!(" {}", padded.collect::<Vec<_>>().join("  "))
                };
                lines.push(Line::from(join(columns)).yellow());
                lines.extend(rows.iter().map(|r| Line::from(join(r))));
            }
        }
    }
    lines
}

/// Flow widgets into columns, each one placed in the shortest column.
fn draw_widgets(f: &mut Frame, widgets: &[WidgetView], area: Rect) {
    let columns = (area.width / 38).clamp(1, 3);
    let width = area.width / columns;
    let mut used = vec![0u16; columns as usize];
    for widget in widgets {
        let lines = widget_lines(widget, width.saturating_sub(3) as usize);
        let col = (0..used.len()).min_by_key(|i| used[*i]).unwrap_or(0);
        let height = (lines.len() as u16 + 2).min(area.height - used[col]);
        if height < 3 {
            continue; // no room left; the web panel shows everything
        }
        let spot = Rect::new(area.x + col as u16 * width, area.y + used[col], width, height);
        f.render_widget(Paragraph::new(lines).block(panel(widget.title.clone(), false)), spot);
        used[col] += height;
    }
}

// -------------------------------------------------------------------- config

/// A stored value the way a person would name it, e.g. "#general".
fn display_value(kind: ConfigType, value: &str, discord: &DiscordState) -> Span<'static> {
    let named = |list: &[(String, String)]| list.iter().find(|c| c.0 == value).map(|c| c.1.clone());
    if value.is_empty() {
        return "(not set)".dark_gray();
    }
    match kind {
        ConfigType::Channel => match named(&discord.channels) {
            Some(name) => format!("#{}", name).cyan(),
            None => format!("{} (unknown channel)", value).red(),
        },
        ConfigType::Category => match named(&discord.categories) {
            Some(name) => name.yellow(),
            None => format!("{} (unknown category)", value).red(),
        },
        ConfigType::Role => match discord.roles.iter().find(|r| r.id == value) {
            Some(r) if r.color == (0, 0, 0) => format!("@{}", r.name).into(),
            Some(r) => format!("@{}", r.name).fg(Color::Rgb(r.color.0, r.color.1, r.color.2)),
            None => format!("{} (unknown role)", value).red(),
        },
        ConfigType::Enum => value.to_string().green(),
        ConfigType::Boolean if value == "true" => "on".green(),
        ConfigType::Boolean => "off".red(),
        _ => value.to_string().into(),
    }
}

/// Render lines so that the block starting at `selected` stays visible.
fn draw_scrolled(f: &mut Frame, lines: Vec<Line>, selected: usize, block: Block, area: Rect) {
    let height = block.inner(area).height as usize;
    let scroll = (selected + 4).saturating_sub(height).min(selected) as u16;
    f.render_widget(Paragraph::new(lines).scroll((scroll, 0)).block(block), area);
}

fn setting_lines<'a>(
    lines: &mut Vec<Line<'a>>,
    name: &'a str,
    description: Option<&'a str>,
    value: Span<'a>,
    selected: bool,
    typing: Option<&str>,
) {
    let style = if selected { HIGHLIGHT } else { Style::new().fg(Color::Yellow) };
    lines.push(Line::from(Span::styled(format!(" {} ", name), style)));
    if let Some(d) = description {
        lines.push(Line::styled(format!(" {}", d), HINT));
    }
    lines.push(match typing {
        Some(text) if selected => {
            Line::from(Span::styled(format!(" [ {}_ ]", text), Style::new().fg(Color::White).bg(Color::DarkGray)))
        }
        _ => Line::from(vec![" [ ".into(), value, " ]".into()]),
    });
    lines.push(Line::default());
}

fn draw_config(f: &mut Frame, state: &mut AppState, area: Rect, h: &Handles) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(30), Constraint::Percentage(70)]).areas(area);
    let focused = state.focus == Focus::Main;
    let names = plugin_names(h.admin.registry());
    if names.is_empty() {
        let text = "\n No settings yet. They appear once plugins have loaded.";
        return f.render_widget(Paragraph::new(text).style(HINT).block(panel("Settings", focused)), area);
    }
    // Plugins can disappear on reload
    state.plugin_index = state.plugin_index.min(names.len() - 1);
    let plugin = &names[state.plugin_index];

    let mut list = ListState::default().with_selected(Some(state.plugin_index));
    let items = List::new(names.iter().map(|n| n.as_str()))
        .highlight_symbol("> ")
        .highlight_style(Style::new().fg(Color::Green).bold())
        .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
        .block(panel("Plugins", focused && state.config_pane == ConfigPane::Plugins));
    f.render_stateful_widget(items, left, &mut list);

    let registry = h.admin.registry().lock().unwrap();
    let Some(schema) = registry.get(plugin) else { return };
    state.field_index = state.field_index.min(schema.fields.len().saturating_sub(1));
    let discord = h.admin.discord().lock().unwrap();
    let typing = state.text_box.as_ref().map(|t| t.text.as_str());
    let mut lines = vec![Line::default()];
    let mut selected_line = 0;

    let open_list = schema.fields.get(state.field_index).filter(|f| f.field_type == ConfigType::List);
    match (state.config_pane, open_list) {
        (ConfigPane::List, Some(field)) => {
            state.list_index = state.list_index.min(field.list_items.len().saturating_sub(1));
            if field.list_items.is_empty() {
                lines.push(Line::styled(" Nothing here yet. Press n to add an item.", HINT));
            }
            for (i, item) in field.list_items.iter().enumerate() {
                let mut spans = vec![Span::from(format!(" #{} ", i + 1))];
                for sub in &field.item_schema {
                    let value = item.get(&sub.key).map(String::as_str).unwrap_or("");
                    spans.push(format!(" {}: ", sub.name).dark_gray());
                    spans.push(display_value(sub.field_type, value, &discord));
                }
                let mut line = Line::from(spans);
                if i == state.list_index {
                    selected_line = lines.len();
                    line.spans.iter_mut().for_each(|s| s.style = HIGHLIGHT);
                }
                lines.push(line);
            }
            let title = format!("{} ({})", field.name, field.list_items.len());
            draw_scrolled(f, lines, selected_line, panel(title, focused), right);
        }
        (ConfigPane::Item, Some(field)) => {
            for (i, sub) in field.item_schema.iter().enumerate() {
                let selected = i == state.item.cursor;
                if selected {
                    selected_line = lines.len();
                }
                let value = state.item.values.get(&sub.key).map(String::as_str).unwrap_or("");
                let value = display_value(sub.field_type, value, &discord);
                setting_lines(&mut lines, &sub.name, None, value, selected, typing);
            }
            let title = match state.item.index {
                Some(i) => format!("{}: item #{}", field.name, i + 1),
                None => format!("{}: new item", field.name),
            };
            draw_scrolled(f, lines, selected_line, panel(title, focused), right);
        }
        _ => {
            let active = state.config_pane != ConfigPane::Plugins;
            for (i, field) in schema.fields.iter().enumerate() {
                let selected = active && i == state.field_index;
                if selected {
                    selected_line = lines.len();
                }
                let value = if field.field_type == ConfigType::List {
                    format!("{} items", field.list_items.len()).into()
                } else {
                    display_value(field.field_type, &field.default_value, &discord)
                };
                setting_lines(&mut lines, &field.name, Some(&field.description), value, selected, typing);
            }
            draw_scrolled(f, lines, selected_line, panel(format!("⚙ {}", plugin), focused && active), right);
        }
    }
}

fn draw_picker(f: &mut Frame, picker: &Picker, area: Rect) {
    let area = popup(area, 50, 20);
    f.render_widget(Clear, area);
    let visible = picker.visible();
    let items = visible.iter().map(|c| {
        let color = c.color.map_or(Color::Reset, |(r, g, b)| Color::Rgb(r, g, b));
        ListItem::new(format!(" {}", c.label)).style(color)
    });
    let title = if picker.filter.is_empty() {
        format!("{} (type to search)", picker.title)
    } else {
        format!("{}: {}_", picker.title, picker.filter)
    };
    let mut selected = ListState::default().with_selected(Some(picker.index));
    f.render_stateful_widget(
        List::new(items).highlight_style(HIGHLIGHT).block(panel(title, true)),
        area,
        &mut selected,
    );
}

// ------------------------------------------------------------------- plugins

fn draw_plugins(f: &mut Frame, state: &mut AppState, area: Rect) {
    let [tabs, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let tab = |label: &'static str, on: bool| {
        Span::styled(label, if on { Style::new().fg(Color::Black).bg(Color::Cyan).bold() } else { HINT })
    };
    f.render_widget(
        Line::from(vec![
            " ".into(),
            tab(" Installed ", !state.community_tab),
            " ".into(),
            tab(" Community ", state.community_tab),
        ]),
        tabs,
    );
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(body);
    let focused = state.focus == Focus::Main;
    let mut details = vec![Line::default()];

    let (items, index): (Vec<ListItem>, usize) = if state.community_tab {
        state.catalog_index = state.catalog_index.min(state.catalog.len().saturating_sub(1));
        let installed = |id: &str| state.installed.iter().find(|p| p.id == id);
        let badge = |entry: &crate::types::PluginEntry| match installed(&entry.id) {
            None => ("", Color::Reset),
            Some(p) if p.version.as_ref().is_some_and(|v| *v != entry.version) => ("[UPDATE]", Color::Yellow),
            Some(_) => ("[INSTALLED]", Color::Green),
        };
        if let Some(e) = state.catalog.get(state.catalog_index) {
            details.push(Line::from(format!(" {}", e.name)).cyan().bold());
            details.push(Line::styled(format!(" v{} by {}", e.version, e.author), HINT));
            details.push(Line::default());
            details.push(Line::from(format!(" {}", e.description)));
            if !e.tags.is_empty() {
                details.push(Line::default());
                details.push(Line::from(format!(" Tags: {}", e.tags.join(", "))).yellow());
            }
            let (text, color) = badge(e);
            details.push(Line::default());
            details.push(Line::from(format!(" {}", text)).fg(color));
        }
        details.push(Line::default());
        details.push(Line::from(format!(" {}", state.catalog_status)).yellow());
        let items = state.catalog.iter().map(|e| {
            let (text, color) = badge(e);
            ListItem::new(format!("{} {}", e.name, text)).style(color)
        });
        (items.collect(), state.catalog_index)
    } else {
        state.installed_index = state.installed_index.min(state.installed.len().saturating_sub(1));
        let look = |s: &str| match s {
            "loaded" => ("●", Color::Green),
            "failed" => ("✗", Color::Red),
            "disabled" => ("○", Color::DarkGray),
            _ => ("…", Color::Yellow),
        };
        if let Some(p) = state.installed.get(state.installed_index) {
            let (_, color) = look(p.state);
            details.push(Line::from(format!(" {}", p.id)).cyan().bold());
            details.push(Line::from(format!(" {}", p.state)).fg(color));
            details.push(Line::default());
            details.push(Line::from(format!(" {} slash commands", p.commands)));
            if let Some(v) = &p.version {
                details.push(Line::from(format!(" v{} from the community list", v)));
            }
            if let Some(error) = &p.error {
                details.push(Line::default());
                details.push(Line::from(format!(" {}", error.replace('\n', " "))).red());
            }
        }
        let items = state.installed.iter().map(|p| {
            let (mark, color) = look(p.state);
            ListItem::new(format!("{} {}", mark, p.id)).style(color)
        });
        (items.collect(), state.installed_index)
    };

    let mut selected = ListState::default().with_selected(Some(index));
    let title = if state.community_tab { "Community Plugins" } else { "Installed Plugins" };
    let list = List::new(items).highlight_symbol("> ").highlight_style(HIGHLIGHT).block(panel(title, focused));
    f.render_stateful_widget(list, left, &mut selected);
    f.render_widget(Paragraph::new(details).wrap(Wrap { trim: false }).block(panel("Details", false)), right);
}

// ----------------------------------------------------------------- web panel

fn draw_web(f: &mut Frame, state: &AppState, area: Rect, h: &Handles) {
    let config = h.web.config();
    let on_off = if config.enabled { "on".green() } else { "off".red() };
    let access = if config.network { "Anyone on your network" } else { "This computer only" };
    let password = if config.password_hash.is_empty() { "not set".red() } else { "set (hidden)".green() };
    let rows: [(&str, &str, Span); WEB_ROWS] = [
        ("Web Panel", "Manage the bot from a browser", on_off),
        ("Who can open it", "Everyone still needs the password", access.cyan()),
        ("Port", "The number at the end of the address", config.port.to_string().into()),
        ("Password", "Changing it signs everyone out", password),
    ];

    let typing = state.text_box.as_ref().map(|t| match t.target {
        Target::WebPassword => "•".repeat(t.text.chars().count()),
        _ => t.text.clone(),
    });
    let mut lines = vec![
        Line::default(),
        match h.web.status() {
            WebStatus::Running(url) => {
                Line::from(vec![" ● Running at ".green(), url.cyan().bold().underlined()])
            }
            WebStatus::Failed(error) => Line::from(format!(" ✗ {}", error)).red(),
            WebStatus::Off => Line::from(" ○ Off").dark_gray(),
        },
        Line::default(),
    ];
    let mut selected_line = 0;
    for (i, (name, description, value)) in rows.into_iter().enumerate() {
        if i == state.web_index {
            selected_line = lines.len();
        }
        setting_lines(&mut lines, name, Some(description), value, i == state.web_index, typing.as_deref());
    }
    lines.push(Line::styled(" To use it from outside your network, put it behind an HTTPS reverse proxy.", HINT));
    draw_scrolled(f, lines, selected_line, panel("Web Panel", state.focus == Focus::Main), area);
}

// ---------------------------------------------------------------------- help

fn draw_help(f: &mut Frame, area: Rect) {
    let key = |k: String, text: &str| Line::from(vec![format!("  {:<8}", k).yellow(), text.to_string().into()]);
    let mut lines = vec![Line::default()];
    lines.extend(View::ALL.iter().map(|(_, k, label)| key(k.to_string(), label)));
    lines.push(Line::default());
    lines.push(key("r".into(), "Reload plugins and sync slash commands"));
    lines.push(key("u".into(), "Refresh channels, roles and members"));
    lines.push(key("U".into(), "Check for a new version and install it"));
    lines.push(key(":".into(), "Lua console, e.g. navi.db.get(\"x\")"));
    lines.push(key("Tab".into(), "Move between panels"));
    lines.push(key("q".into(), "Quit"));
    lines.push(Line::default());
    lines.push(Line::styled("  Press any key to close", HINT));
    let area = popup(area, 54, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    f.render_widget(Paragraph::new(lines).block(panel("Keys", true)), area);
}
