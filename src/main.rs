mod admin;
mod commands;
mod demo;
mod engine;
mod events;
mod hub;
mod log;
mod tui;
mod types;
mod updater;
mod web;

use admin::Admin;
use engine::config::ListEdit;
use hub::LogHub;
use poise::serenity_prelude as serenity;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use types::{AdminCommand, BotEvent, Data, Error, LogLevel};

const HELP: &str = "\
NaviBot: a self-hosted Discord bot with Lua plugins

Usage: navi_bot [OPTIONS]

  --headless   Run without the terminal UI and log to stdout (Docker, systemd)
  --demo       Try the UI with made-up data. Doesn't connect to Discord
  --version    Print the version
  --help       Print this help

Settings are read from .env (DISCORD_TOKEN) and web.json (web panel).
For headless setups the web panel can also be configured with NAVI_WEB_PASSWORD,
NAVI_WEB_PORT and NAVI_WEB_NETWORK=true.";

fn main() -> Result<(), Error> {
    let (mut headless, mut demo) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--headless" => headless = true,
            "--demo" => demo = true,
            "--version" | "-V" => {
                println!("navi_bot {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("{}", HELP);
                return Ok(());
            }
            other => {
                eprintln!("Unknown option: {}\n\n{}", other, HELP);
                std::process::exit(2);
            }
        }
    }

    // When running as an installed binary from PATH, plugins/ won't be in the
    // shell's CWD. Switch to the binary's directory so all relative paths resolve.
    // Skip this when running via `cargo run` — the project root already has plugins/.
    if !Path::new("plugins").exists() {
        if let Some(dir) = std::env::current_exe()?.parent() {
            std::env::set_current_dir(dir)?;
        }
    }

    // Load .env from wherever CWD ended up (project root for dev, exe_dir for installed)
    dotenvy::dotenv().ok();

    // Everything (bot, plugins, web panel) reports into bot_tx. A small task tees
    // log lines into the hub and passes the events on to the TUI.
    let (bot_tx, bot_rx) = unbounded_channel::<BotEvent>();
    let (tui_tx, tui_rx) = unbounded_channel::<BotEvent>();
    let (cmd_tx, cmd_rx) = unbounded_channel::<AdminCommand>();
    log::init(bot_tx.clone());

    let demo_dir = if demo { Some(demo::prepare()?) } else { None };
    let base = demo_dir.clone().unwrap_or_default();
    let admin = Admin::new(base.join("plugins"), Default::default(), Default::default(), bot_tx.clone());
    let hub = LogHub::default();
    let web = web::Web::new(base.join("web.json"), admin.clone(), hub.clone());

    if !headless {
        tui::install_panic_hook();
    }

    let failed = Arc::new(AtomicBool::new(false));
    let bot = Bot {
        admin: admin.clone(),
        web: web.clone(),
        bot_tx,
        db: base.join("navi.db"),
        demo,
        headless: headless.then(|| (cmd_tx.clone(), failed.clone())),
    };
    let (done_tx, done_rx) = std_mpsc::channel::<()>();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("failed to start the async runtime");
        rt.block_on(async {
            tokio::spawn(tee_events(bot_rx, hub, (!headless).then_some(tui_tx)));
            bot.run(cmd_rx).await;
        });
        rt.shutdown_timeout(Duration::from_secs(1));
        let _ = done_tx.send(());
    });

    let result = if headless {
        run_headless(&cmd_tx, &done_rx);
        Ok(())
    } else {
        tui::run(cmd_tx.clone(), tui_rx, admin, web)
    };

    // Let the bot say goodbye to Discord, but never hang on exit
    let _ = cmd_tx.send(AdminCommand::Shutdown);
    let _ = done_rx.recv_timeout(Duration::from_secs(5));
    if let Some(dir) = demo_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    if failed.load(Ordering::Relaxed) {
        std::process::exit(1);
    }
    result
}

/// Wait for Ctrl-C / SIGTERM, or for the bot to stop by itself.
fn run_headless(cmd_tx: &UnboundedSender<AdminCommand>, done_rx: &std_mpsc::Receiver<()>) {
    let cmd_tx = cmd_tx.clone();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        rt.block_on(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                if let Ok(mut term) = signal(SignalKind::terminate()) {
                    tokio::select! {
                        _ = term.recv() => {}
                        _ = tokio::signal::ctrl_c() => {}
                    }
                    return;
                }
            }
            let _ = tokio::signal::ctrl_c().await;
        });
        let _ = cmd_tx.send(AdminCommand::Shutdown);
    });
    let _ = done_rx.recv();
}

/// `tui` is None when headless; log lines are then printed instead.
async fn tee_events(
    mut rx: UnboundedReceiver<BotEvent>,
    hub: LogHub,
    tui: Option<UnboundedSender<BotEvent>>,
) {
    while let Some(event) = rx.recv().await {
        if let BotEvent::Log(level, text) = &event {
            hub.push(*level, text.clone());
            if tui.is_none() {
                println!("{} {}", level.tag(), text);
            }
        }
        if let Some(tui) = &tui {
            let _ = tui.send(event);
        }
    }
}

/// When headless: how to stop the program and mark it as failed.
type Headless = Option<(UnboundedSender<AdminCommand>, Arc<AtomicBool>)>;

struct Bot {
    admin: Admin,
    web: web::Web,
    bot_tx: UnboundedSender<BotEvent>,
    db: PathBuf,
    demo: bool,
    headless: Headless,
}

impl Bot {
    /// Without a UI nobody would notice a dead bot, so stop with an error code
    /// and let Docker or systemd restart it.
    fn give_up(headless: &Headless) {
        if let Some((cmd_tx, failed)) = headless {
            failed.store(true, Ordering::Relaxed);
            let _ = cmd_tx.send(AdminCommand::Shutdown);
        }
    }

    async fn run(self, cmd_rx: UnboundedReceiver<AdminCommand>) {
        self.web.start_from_disk().await;

        let shards = if self.demo {
            if let Err(e) = demo::start(&self.admin, &self.db, self.bot_tx.clone()) {
                self.admin.log(LogLevel::Error, format!("Demo failed to start: {}", e));
            }
            None
        } else {
            match self.connect().await {
                Ok(shards) => Some(shards),
                Err(e) => {
                    self.admin.log(LogLevel::Error, e.to_string());
                    Self::give_up(&self.headless);
                    None
                }
            }
        };

        self.admin_loop(cmd_rx).await;

        self.web.stop().await;
        if let Some(shards) = shards {
            shards.shutdown_all().await;
        }
    }

    async fn connect(&self) -> Result<Arc<serenity::ShardManager>, Error> {
        let token = std::env::var("DISCORD_TOKEN")
            .map_err(|_| "DISCORD_TOKEN not set — add it to your .env file")?;
        let intents = serenity::GatewayIntents::non_privileged()
            | serenity::GatewayIntents::MESSAGE_CONTENT
            | serenity::GatewayIntents::GUILD_MEMBERS;

        let (admin, tx, db) = (self.admin.clone(), self.bot_tx.clone(), self.db.clone());
        let framework = poise::Framework::builder()
            .options(poise::FrameworkOptions {
                commands: vec![commands::reload(), commands::sync()],
                prefix_options: poise::PrefixFrameworkOptions {
                    prefix: Some("!".into()),
                    ..Default::default()
                },
                event_handler: |ctx, event, framework, data| {
                    Box::pin(events::event_handler(ctx, event, framework, data))
                },
                ..Default::default()
            })
            .setup(move |ctx, ready, framework| {
                Box::pin(async move {
                    poise::builtins::register_globally(ctx, &framework.options().commands).await?;
                    let data = start_engine(&admin, ctx, &db, tx);
                    match &data {
                        Ok(_) => {
                            let mut state = admin.discord().lock().unwrap();
                            state.connected = true;
                            state.bot_name = ready.user.name.clone();
                            drop(state);
                            admin.log(LogLevel::Info, "Bot is Online!");
                        }
                        Err(e) => admin.log(LogLevel::Error, format!("CRITICAL ERROR: {}", e)),
                    }
                    data
                })
            })
            .build();

        let mut client = serenity::ClientBuilder::new(token, intents)
            .framework(framework)
            .await
            .map_err(|e| format!("Couldn't log in to Discord: {}. Check DISCORD_TOKEN in .env", e))?;
        let shards = client.shard_manager.clone();
        let (admin, headless) = (self.admin.clone(), self.headless.clone());
        tokio::spawn(async move {
            if let Err(why) = client.start().await {
                admin.log(LogLevel::Error, format!("Discord client error: {}", why));
                Self::give_up(&headless);
            }
            admin.discord().lock().unwrap().connected = false;
        });
        Ok(shards)
    }

    async fn admin_loop(&self, mut rx: UnboundedReceiver<AdminCommand>) {
        while let Some(cmd) = rx.recv().await {
            let admin = self.admin.clone();
            // Commands that only touch Lua/SQLite run inline, so they stay in order
            let result = match cmd {
                AdminCommand::Shutdown => {
                    admin.log(LogLevel::Info, "Shutting down...");
                    break;
                }
                AdminCommand::Reload => blocking(move || admin.reload().map(|_| ())).await,
                AdminCommand::TogglePlugin(id) => blocking(move || admin.toggle(&id)).await,
                AdminCommand::RemovePlugin(id) => blocking(move || admin.remove_plugin(&id)).await,
                AdminCommand::SaveConfig { plugin, key, value } => {
                    blocking(move || admin.save_config(&plugin, &key, &value)).await
                }
                AdminCommand::AppendListItem { plugin, key, item } => {
                    blocking(move || admin.edit_list(&plugin, &key, ListEdit::Append(item), None)).await
                }
                AdminCommand::UpdateListItem { plugin, key, index, item } => {
                    blocking(move || admin.edit_list(&plugin, &key, ListEdit::Update(index, item), None)).await
                }
                AdminCommand::DeleteListItem { plugin, key, index } => {
                    blocking(move || admin.edit_list(&plugin, &key, ListEdit::Delete(index), None)).await
                }
                AdminCommand::RunLua(code) => {
                    admin.log(LogLevel::Info, format!("> {}", code));
                    blocking(move || {
                        let output = admin.console(&code)?;
                        if !output.is_empty() {
                            admin.log(LogLevel::Info, output);
                        }
                        Ok(())
                    })
                    .await
                }
                AdminCommand::RenderWidgets => {
                    let tx = self.bot_tx.clone();
                    blocking(move || {
                        if admin.ready() {
                            let _ = tx.send(BotEvent::Widgets(admin.widgets()?));
                        }
                        Ok(())
                    })
                    .await
                }
                AdminCommand::ApplyWeb(config, password) => {
                    self.web.apply(config, password).await;
                    Ok(())
                }
                AdminCommand::RefreshCache => {
                    admin.log(LogLevel::Info, "Fetching latest roles and channels...");
                    tokio::spawn(async move {
                        if let Err(e) = admin.refresh_cache().await {
                            admin.log(LogLevel::Error, format!("Couldn't refresh the cache: {}", e));
                        }
                    });
                    Ok(())
                }
                AdminCommand::CheckUpdate => {
                    tokio::spawn(updater::check_and_update(self.bot_tx.clone()));
                    Ok(())
                }
                AdminCommand::FetchPluginList => {
                    let tx = self.bot_tx.clone();
                    tokio::spawn(async move {
                        let _ = tx.send(match admin.fetch_manifest().await {
                            Ok(entries) => BotEvent::PluginList(entries),
                            Err(e) => BotEvent::PluginError(format!("Couldn't load the plugin list: {}", e)),
                        });
                    });
                    Ok(())
                }
                AdminCommand::InstallPlugin(id) => {
                    let tx = self.bot_tx.clone();
                    tokio::spawn(async move {
                        let mut result = admin.install_plugin(&id).await;
                        if result.is_ok() {
                            let admin = admin.clone();
                            result = blocking(move || admin.reload().map(|_| ())).await;
                        }
                        let _ = tx.send(match result {
                            Ok(()) => BotEvent::PluginInstalled(id),
                            Err(e) => BotEvent::PluginError(format!("Install failed: {}", e)),
                        });
                    });
                    Ok(())
                }
            };
            if let Err(e) = result {
                self.admin.log(LogLevel::Error, e);
            }
        }
    }
}

fn start_engine(
    admin: &Admin,
    ctx: &serenity::Context,
    db: &Path,
    tx: UnboundedSender<BotEvent>,
) -> Result<Data, Error> {
    let engine = engine::init(
        &ctx.http,
        Some(ctx.shard.clone()),
        db,
        tx.clone(),
        admin.registry().clone(),
        admin.discord().clone(),
        admin.intervals().clone(),
    )?;
    let lua = engine.lua.clone();
    admin.attach(engine);
    admin.attach_http(ctx.http.clone());
    tokio::task::block_in_place(|| admin.reload())?;
    Ok(Data {
        lua,
        tui_tx: tx,
        discord_state: admin.discord().clone(),
        metrics: admin.metrics().clone(),
        admin: admin.clone(),
    })
}

/// Run work that takes the Lua or SQLite lock without stalling the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(format!("internal error: {}", e)))
}
