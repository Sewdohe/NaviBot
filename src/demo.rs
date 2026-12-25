//! `--demo`: the real UI, engine and plugins with made-up data and no Discord.
//!
//! Runs in a temporary directory, so it never touches navi.db, plugins/ or web.json.

use crate::admin::Admin;
use crate::types::{BotEvent, DiscordRole, Error, GuildInfo, LogLevel};
use poise::serenity_prelude as serenity;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

const PEOPLE: [(&str, &str); 8] = [
    ("900000000000000001", "pixel_pat"),
    ("900000000000000002", "moss"),
    ("900000000000000003", "tuxedo_sam"),
    ("900000000000000004", "ferris"),
    ("900000000000000005", "nightowl"),
    ("900000000000000006", "juniper"),
    ("900000000000000007", "byte_me"),
    ("900000000000000008", "quiet_storm"),
];

pub fn prepare() -> Result<PathBuf, Error> {
    let dir = std::env::temp_dir().join(format!("navibot-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins"))?;
    for entry in std::fs::read_dir("plugins")?.flatten() {
        if entry.path().extension().is_some_and(|e| e == "lua") {
            std::fs::copy(entry.path(), dir.join("plugins").join(entry.file_name()))?;
        }
    }
    Ok(dir)
}

pub fn start(admin: &Admin, db: &Path, tx: UnboundedSender<BotEvent>) -> Result<(), Error> {
    fill_discord_state(admin);
    // Any request goes to a closed local port instead of discord.com
    let http = Arc::new(serenity::HttpBuilder::new("demo").proxy("http://127.0.0.1:9").ratelimiter_disabled(true).build());
    seed(&rusqlite::Connection::open(db)?)?;
    let engine = crate::engine::init(
        &http,
        None,
        db,
        tx,
        admin.registry().clone(),
        admin.discord().clone(),
        admin.intervals().clone(),
    )?;
    let lua = engine.lua.clone();
    admin.attach(engine);
    tokio::task::block_in_place(|| admin.reload())?;
    admin.log(LogLevel::Warn, "Demo mode: made-up data, not connected to Discord.");

    // A little pretend traffic so the dashboard has something to show
    let admin = admin.clone();
    tokio::spawn(async move {
        for n in 0..u64::from(u32::MAX) {
            tokio::time::sleep(Duration::from_millis(700 + (n * 7919) % 2600)).await;
            let (id, name) = PEOPLE[(n * n + n / 3) as usize % PEOPLE.len()];
            admin.metrics().message();
            if n % 6 == 5 {
                admin.metrics().command();
            }
            let lua = lua.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let lua = lua.lock().unwrap_or_else(|e| e.into_inner());
                let _ = lua
                    .load(format!(
                        "on_message({{ content = 'hello!', author = '{name}', author_id = '{id}', \
                         author_bot = false, channel_id = '800000000000000002', message_id = '1', \
                         guild_id = '700000000000000001', member_roles = {{}}, mentions = {{}} }})"
                    ))
                    .exec();
            })
            .await;
        }
    });
    Ok(())
}

fn fill_discord_state(admin: &Admin) {
    let mut state = admin.discord().lock().unwrap();
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect()
    };
    state.connected = true;
    state.bot_name = "NaviBot (demo)".into();
    state.guilds.insert(
        "700000000000000001".into(),
        GuildInfo { name: "The Demo Garage".into(), members: PEOPLE.len() as u64 },
    );
    state.guild_owners.insert("700000000000000001".into(), PEOPLE[0].0.into());
    state.channels = pairs(&[
        ("800000000000000001", "announcements"),
        ("800000000000000002", "general"),
        ("800000000000000003", "level-ups"),
        ("800000000000000004", "mod-log"),
        ("800000000000000005", "welcome"),
    ]);
    state.categories = pairs(&[("810000000000000001", "Community"), ("810000000000000002", "Staff")]);
    let roles = [
        ("Admin", (243, 139, 168), 1),
        ("Moderator", (250, 179, 135), 2),
        ("Regular", (166, 227, 161), 5),
        ("Verified", (137, 180, 250), 7),
    ];
    for (i, (name, color, holders)) in roles.into_iter().enumerate() {
        let id = format!("82000000000000000{}", i + 1);
        for (user, _) in &PEOPLE[..holders] {
            state.member_roles.entry(user.to_string()).or_default().push(id.clone());
        }
        state.roles.push(DiscordRole { id, name: name.into(), color });
    }
    state.usernames = pairs(&PEOPLE).into_iter().collect();
    for (id, _) in PEOPLE {
        state.member_roles.entry(id.into()).or_default();
    }
}

fn seed(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    db.execute("CREATE TABLE kv_store (key TEXT PRIMARY KEY, value TEXT)", ())?;
    let put = |k: String, v: String| {
        db.execute("INSERT OR REPLACE INTO kv_store (key, value) VALUES (?1, ?2)", (k, v))
    };
    for (i, (id, _)) in PEOPLE.iter().enumerate() {
        let n = (PEOPLE.len() - i) as u64;
        put(format!("leveling:xp:{id}"), (n * n * 47 + 85).to_string())?;
        put(format!("economy:balance:{id}"), ((n * 7919) % 2400 + 60).to_string())?;
    }
    put("stats:total_messages".into(), "4821".into())?;
    put("stats:total_joins".into(), "37".into())?;
    put("stats:total_levelups".into(), "112".into())?;
    put("stats:total_transfers".into(), "19".into())?;
    put("config:leveling:levelup_channel".into(), "800000000000000003".into())?;
    put("config:leveling:role_rewards:0".into(), r#"{"level":"5","role_id":"820000000000000003"}"#.into())?;
    put("config:leveling:role_rewards:_count".into(), "1".into())?;
    put("config:permissions:mappings:0".into(), r#"{"role_id":"820000000000000001","level":"admin"}"#.into())?;
    put("config:permissions:mappings:_count".into(), "1".into())?;
    put(
        "warns:900000000000000007".into(),
        r#"[{"reason":"Spamming","mod_id":"900000000000000001","mod_name":"pixel_pat","timestamp":1766000000}]"#.into(),
    )?;
    Ok(())
}
