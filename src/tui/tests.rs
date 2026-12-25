use super::*;
use crate::engine::tests::{bot, TestBot};
use crate::hub::LogHub;
use crate::types::{DiscordRole, LogLevel};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use state::*;
use tokio::sync::mpsc::unbounded_channel;

struct Ui {
    _bot: TestBot,
    state: AppState,
    handles: Handles,
    sent: UnboundedReceiver<AdminCommand>,
}

fn ui() -> Ui {
    let bot = bot(&[(
        "shop",
        r#"navi.register_config("shop", {
             { key = "price", name = "Price", description = "Cost", type = "number", default = 5 },
             { key = "chan", name = "Channel", description = "Where", type = "channel", default = "" },
             { key = "open", name = "Open", description = "", type = "boolean", default = "true" },
             { key = "rewards", name = "Rewards", description = "", type = "list", item_schema = {
                 { key = "level", name = "Level", type = "number" },
                 { key = "role_id", name = "Role", type = "role" } } } })
           navi.register_widget("w", "My Widget", function()
             return { { type = "bar", label = "x", value = 1, max = 0 },
                      { type = "table", columns = { "A" }, rows = { { "cell" } } } } end)"#,
    )]);
    {
        let mut discord = bot.admin.discord().lock().unwrap();
        discord.channels = vec![("1".into(), "general".into()), ("2".into(), "mods".into())];
        discord.roles = vec![DiscordRole { id: "9".into(), name: "Admin".into(), color: (1, 2, 3) }];
    }
    let (tx, sent) = unbounded_channel();
    let web = Web::new(bot.dir.join("web.json"), bot.admin.clone(), LogHub::default());
    let handles = Handles { tx, admin: bot.admin.clone(), web };
    Ui { _bot: bot, state: AppState::default(), handles, sent }
}


impl Ui {
    fn key(&mut self, code: KeyCode) -> bool {
        input::handle_key(KeyEvent::new(code, KeyModifiers::NONE), &mut self.state, &self.handles)
    }

    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    fn screen(&mut self, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| draw::draw(f, &mut self.state, &self.handles)).unwrap();
        terminal.backend().to_string()
    }

    /// Open the settings of "shop" (after "permissions" in the list).
    fn open_shop(&mut self) {
        self.typed("c");
        self.key(KeyCode::Down);
        self.key(KeyCode::Enter);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_view_draws_at_every_size() {
    let mut ui = ui();
    ui.state.widgets = ui.handles.admin.widgets().unwrap();
    ui.state.installed = ui.handles.admin.plugins();
    for i in 0..60 {
        ui.state.logs.push((LogLevel::Info, format!("[a.lua] line {i} {}", "long ".repeat(40))));
    }
    for (_, key, _) in View::ALL {
        ui.key(KeyCode::Char(key));
        for (w, h) in [(120, 40), (80, 24), (40, 10), (21, 4), (5, 2), (1, 1)] {
            ui.screen(w, h);
            ui.state.show_help = true;
            ui.screen(w, h);
            ui.state.show_help = false;
        }
    }
    ui.typed("h");
    assert!(ui.screen(120, 40).contains("My Widget"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newest_log_line_stays_visible() {
    let mut ui = ui();
    for i in 0..60 {
        ui.state.logs.push((LogLevel::Info, format!("line {i} {}", "wrap ".repeat(40))));
    }
    ui.state.logs.push((LogLevel::Warn, "the very last line".into()));
    assert!(ui.screen(80, 24).contains("the very last line"));
    ui.key(KeyCode::Home);
    let top = ui.screen(80, 24);
    assert!(top.contains("line 0") && !top.contains("the very last line"));
    ui.key(KeyCode::End);
    ui.typed("/VERY last");
    let filtered = ui.screen(80, 24);
    assert!(filtered.contains("the very last line") && !filtered.contains("line 59"));
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_a_number_checks_it_first() {
    let mut ui = ui();
    ui.open_shop();
    ui.key(KeyCode::Enter);
    ui.typed("x");
    ui.key(KeyCode::Enter);
    assert!(ui.state.notice.as_ref().unwrap().contains("not a number"));
    assert!(ui.sent.try_recv().is_err());
    ui.key(KeyCode::Backspace);
    ui.typed("0q"); // q is text here, not quit
    ui.key(KeyCode::Backspace);
    ui.key(KeyCode::Enter);
    let Ok(AdminCommand::SaveConfig { key, value, .. }) = ui.sent.try_recv() else { panic!() };
    assert_eq!((key.as_str(), value.as_str()), ("price", "50"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pickers_search_and_can_clear() {
    let mut ui = ui();
    ui.open_shop();
    ui.key(KeyCode::Down);
    ui.key(KeyCode::Enter);
    ui.typed("mod");
    assert!(ui.screen(100, 30).contains("#mods"));
    ui.key(KeyCode::Enter);
    let Ok(AdminCommand::SaveConfig { value, .. }) = ui.sent.try_recv() else { panic!() };
    assert_eq!(value, "2");
    ui.key(KeyCode::Enter);
    ui.key(KeyCode::Enter); // the first choice is "(not set)"
    let Ok(AdminCommand::SaveConfig { value, .. }) = ui.sent.try_recv() else { panic!() };
    assert_eq!(value, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn list_items_are_added_from_the_keyboard() {
    let mut ui = ui();
    ui.open_shop();
    ui.key(KeyCode::End);
    ui.key(KeyCode::Enter);
    ui.typed("d"); // nothing to delete
    assert!(ui.sent.try_recv().is_err());
    ui.typed("n");
    ui.key(KeyCode::Enter);
    ui.typed("3");
    ui.key(KeyCode::Enter);
    ui.key(KeyCode::Down);
    ui.key(KeyCode::Enter);
    ui.typed("s"); // typed into the picker's search, not "save"
    assert!(ui.state.picker.is_some() && ui.sent.try_recv().is_err());
    ui.key(KeyCode::Backspace);
    ui.key(KeyCode::Down);
    ui.key(KeyCode::Enter);
    ui.typed("s");
    let Ok(AdminCommand::AppendListItem { item, .. }) = ui.sent.try_recv() else { panic!() };
    assert_eq!((item["level"].as_str(), item["role_id"].as_str()), ("3", "9"));
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_web_panel_on_asks_for_a_password() {
    let mut ui = ui();
    ui.typed("w");
    ui.key(KeyCode::Enter);
    ui.typed("short");
    ui.key(KeyCode::Enter);
    assert!(ui.sent.try_recv().is_err());
    ui.typed(" but longer");
    let screen = ui.screen(100, 30);
    assert!(!screen.contains("longer") && screen.contains("•••"));
    ui.key(KeyCode::Enter);
    let Ok(AdminCommand::ApplyWeb(config, password)) = ui.sent.try_recv() else { panic!() };
    assert!(config.enabled && !config.network);
    assert_eq!(password.as_deref(), Some("short but longer"));
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_plugin_needs_a_yes() {
    let mut ui = ui();
    ui.state.installed = ui.handles.admin.plugins();
    ui.typed("pdn");
    assert!(ui.sent.try_recv().is_err());
    ui.typed("dy");
    assert!(matches!(ui.sent.try_recv(), Ok(AdminCommand::RemovePlugin(id)) if id == "shop"));
}

#[tokio::test(flavor = "multi_thread")]
async fn q_quits_except_while_typing() {
    let mut ui = ui();
    ui.typed(":");
    assert!(!ui.key(KeyCode::Char('q')));
    ui.key(KeyCode::Esc);
    assert!(ui.key(KeyCode::Char('q')));
}
