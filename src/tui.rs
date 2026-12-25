mod draw;
mod input;
mod state;

use crate::admin::Admin;
use crate::types::{AdminCommand, BotEvent};
use crate::web::Web;
use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use state::{AppState, View};
use std::io;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const MAX_LOGS: usize = 500;
const WIDGET_REFRESH: Duration = Duration::from_secs(5);
const PLUGIN_REFRESH: Duration = Duration::from_secs(1);

/// Give the terminal back in a usable state. Safe to call more than once.
pub fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableBracketedPaste, crossterm::cursor::Show);
}

/// A panic on the UI thread restores the terminal before printing. A panic
/// anywhere else goes to the log, because the UI is still on screen.
pub fn install_panic_hook() {
    let ui_thread = std::thread::current().id();
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == ui_thread {
            restore_terminal();
            default(info);
        } else {
            crate::log::error(format!("internal error: {}", info).replace('\n', " "));
        }
    }));
}

/// Everything the UI reads and sends commands to.
pub struct Handles {
    pub tx: UnboundedSender<AdminCommand>,
    pub admin: Admin,
    pub web: Web,
}

impl Handles {
    pub fn send(&self, cmd: AdminCommand) {
        let _ = self.tx.send(cmd);
    }
}

pub fn run(
    tx: UnboundedSender<AdminCommand>,
    mut rx: UnboundedReceiver<BotEvent>,
    admin: Admin,
    web: Web,
) -> Result<(), crate::types::Error> {
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let handles = Handles { tx, admin, web };
    let result = Terminal::new(CrosstermBackend::new(io::stdout()))
        .and_then(|mut terminal| event_loop(&mut terminal, &mut rx, &handles));
    restore_terminal();
    Ok(result?)
}

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    rx: &mut UnboundedReceiver<BotEvent>,
    handles: &Handles,
) -> io::Result<()> {
    let mut state = AppState::default();
    let mut widgets_at: Option<Instant> = None;
    let mut plugins_at: Option<Instant> = None;
    let due = |at: &Option<Instant>, every| at.is_none_or(|t: Instant| t.elapsed() >= every);

    loop {
        while let Ok(event) = rx.try_recv() {
            state.apply(event);
        }
        let extra = state.logs.len().saturating_sub(MAX_LOGS);
        state.logs.drain(..extra);

        if state.view == View::Dashboard && due(&widgets_at, WIDGET_REFRESH) {
            handles.send(AdminCommand::RenderWidgets);
            // Plugins load a moment after start; look again soon until they have
            widgets_at = handles.admin.ready().then(Instant::now);
        }
        if state.view == View::Plugins && due(&plugins_at, PLUGIN_REFRESH) {
            state.installed = handles.admin.plugins();
            plugins_at = Some(Instant::now());
        }

        terminal.draw(|f| draw::draw(f, &mut state, handles))?;

        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if input::handle_key(key, &mut state, handles) {
                        return Ok(());
                    }
                    plugins_at = None;
                }
                Event::Paste(text) => input::handle_paste(&text, &mut state),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
