//! Runs the real engine against temporary plugin folders, without Discord.

use crate::admin::{valid_plugin_id, Admin};
use crate::engine::config::ListEdit;
use crate::types::*;
use poise::serenity_prelude as serenity;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

pub struct TestBot {
    pub admin: Admin,
    pub dir: PathBuf,
    pub events: UnboundedReceiver<BotEvent>,
}

impl Drop for TestBot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A loaded bot with the given plugins: `(file stem, source)`.
pub fn bot(plugins: &[(&str, &str)]) -> TestBot {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("navibot-test-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(dir.join("plugins")).unwrap();
    let (tx, events) = unbounded_channel();
    let admin = Admin::new(dir.join("plugins"), Default::default(), Default::default(), tx.clone());
    let http = Arc::new(serenity::HttpBuilder::new("test").proxy("http://127.0.0.1:9").ratelimiter_disabled(true).build());
    let engine = super::init(
        &http,
        None,
        &dir.join("navi.db"),
        tx,
        admin.registry().clone(),
        admin.discord().clone(),
        admin.intervals().clone(),
    )
    .unwrap();
    admin.attach(engine);
    let bot = TestBot { admin, dir, events };
    for (name, source) in plugins {
        bot.write(name, source);
    }
    bot.admin.reload().unwrap();
    bot
}

impl TestBot {
    fn write(&self, name: &str, source: &str) {
        std::fs::write(self.dir.join("plugins").join(format!("{name}.lua")), source).unwrap();
    }

    fn lua(&self, code: &str) -> String {
        self.admin.console(code).unwrap()
    }

    fn states(&self) -> Vec<(String, bool)> {
        self.admin.report().plugins.into_iter().map(|p| (p.id, p.state == PluginState::Loaded)).collect()
    }
}

fn item(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

const SETTINGS: &str = r#"
navi.register_config("shop", {
  { key = "price", name = "Price", description = "", type = "number", default = 5 },
  { key = "mode", name = "Mode", description = "", type = "enum", options = {"a","b"}, default = "a" },
  { key = "rewards", name = "Rewards", description = "", type = "list", item_schema = {
      { key = "level", name = "Level", type = "number" },
      { key = "role_id", name = "Role", type = "role" } } },
})
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_plugin_does_not_stop_the_others() {
    let bot = bot(&[("a", "x = 1"), ("b", "error('boom')"), ("c", "this is not lua"), ("d", "y = 2")]);
    let want = [("a", true), ("b", false), ("c", false), ("d", true)];
    assert_eq!(bot.states(), want.map(|(id, ok)| (id.to_string(), ok)));
    assert_eq!(bot.lua("y"), "2");
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_load_alphabetically_after_their_dependencies() {
    let bot = bot(&[("a", r#"navi.depends_on("z")"#), ("b", ""), ("m", ""), ("z", "")]);
    let order: Vec<_> = bot.states().into_iter().map(|p| p.0).collect();
    assert_eq!(order, ["z", "a", "b", "m"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_forgets_what_removed_plugins_registered() {
    let bot = bot(&[("shop", &format!("{SETTINGS} navi.create_slash('buy', 'Buy', {{}}, function() end)"))]);
    assert_eq!(bot.admin.commands()[0].usage, "/buy");
    assert!(bot.admin.registry().lock().unwrap().contains_key("shop"));

    bot.admin.remove_plugin("shop").unwrap();
    assert!(bot.admin.commands().is_empty());
    let registry = bot.admin.registry().lock().unwrap();
    assert_eq!(registry.keys().collect::<Vec<_>>(), ["permissions"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_can_be_switched_off_and_on() {
    let bot = bot(&[("a", "ran = (ran or 0) + 1")]);
    bot.admin.set_enabled("a", false).unwrap();
    assert_eq!(bot.admin.plugins()[0].state, "disabled");
    assert_eq!(bot.lua("ran"), "1");
    bot.admin.toggle("a").unwrap();
    assert_eq!(bot.admin.plugins()[0].state, "loaded");
    assert_eq!(bot.lua("ran"), "2");
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_are_grouped_when_a_plugin_has_several() {
    let two = "for _, n in ipairs({'x','y'}) do navi.create_slash(n, 'd', {}, function() end) end";
    let bot = bot(&[("one", "navi.create_slash('solo', 'd', {}, function() end)"), ("pair", two)]);
    let usages: Vec<_> = bot.admin.commands().into_iter().map(|c| c.usage).collect();
    assert_eq!(usages, ["/solo", "/pair x", "/pair y"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn db_keys_are_namespaced_by_plugin() {
    let bot = bot(&[(
        "counter",
        r#"navi.db.set("n", 7)
           function direct() local v = navi.db.get("n") return v end
           local function helper() return navi.db.get("n") end
           function tail() local v = helper() return v end
           function old() return navi.db.get("legacy") end"#,
    )]);
    assert_eq!(bot.lua(r#"navi.db.get("counter:n")"#), "7");
    assert_eq!(bot.lua("direct()"), "7");
    assert_eq!(bot.lua("tail()"), "7");
    // Data saved by v1.2.0 and earlier is still found
    bot.lua(r#"navi.db.set("global:legacy", "kept")"#);
    assert_eq!(bot.lua("old()"), "kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_return_numbers_and_named_columns() {
    let bot = bot(&[]);
    bot.lua("navi.db.set('t:a', 2)");
    bot.lua("navi.db.set('t:b', 40)");
    let sum = "navi.db.query([[SELECT SUM(CAST(value AS INTEGER)) AS total FROM kv_store WHERE key LIKE 't:%']])[1]";
    assert_eq!(bot.lua(&format!("{sum}.total")), "42");
    assert_eq!(bot.lua(&format!("{sum}.key")), "42");
    assert_eq!(bot.lua("navi.db.query([[SELECT key, value FROM kv_store WHERE key = 't:a']])[1].value"), "2");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_are_checked_before_saving() {
    let bot = bot(&[("shop", SETTINGS)]);
    let admin = &bot.admin;
    assert!(admin.save_config("shop", "price", "lots").is_err());
    assert!(admin.save_config("shop", "mode", "c").is_err());
    assert!(admin.save_config("shop", "nope", "1").is_err());
    admin.save_config("shop", "price", "9.5").unwrap();
    assert_eq!(bot.lua("navi.db.get('config:shop:price')"), "9.5");
    // and survive a reload
    admin.reload().unwrap();
    assert_eq!(admin.registry().lock().unwrap()["shop"].fields[0].default_value, "9.5");
}

#[tokio::test(flavor = "multi_thread")]
async fn list_items_can_be_added_changed_and_deleted() {
    let bot = bot(&[("shop", SETTINGS)]);
    let edit = |e, was: Option<&HashMap<String, String>>| bot.admin.edit_list("shop", "rewards", e, was);
    let (one, two) = (item(&[("level", "1"), ("role_id", "11")]), item(&[("level", "2"), ("role_id", "22")]));
    edit(ListEdit::Append(one.clone()), None).unwrap();
    edit(ListEdit::Append(two.clone()), None).unwrap();
    assert!(edit(ListEdit::Append(item(&[("level", "x")])), None).is_err());
    assert_eq!(bot.lua("#navi.db.get_list('config:shop:rewards')"), "2");

    // Someone else's view of the list is out of date
    assert!(edit(ListEdit::Delete(0), Some(&two)).is_err());
    edit(ListEdit::Delete(0), Some(&one)).unwrap();
    assert_eq!(bot.lua("navi.db.get_list('config:shop:rewards')[1].level"), "2");
    assert_eq!(bot.lua("navi.db.get('config:shop:rewards:1')"), "nil");
    assert!(edit(ListEdit::Delete(5), None).is_err());

    bot.admin.reload().unwrap();
    assert_eq!(bot.admin.registry().lock().unwrap()["shop"].fields[2].list_items, [two]);
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_widgets_only_break_themselves() {
    let bot = bot(&[(
        "w",
        r#"navi.register_widget("a_ok", "Fine", function() return { { type = "stat", label = "n", value = 3 } } end)
           navi.register_widget("b_err", "Broken", function() error("nope") end)
           navi.register_widget("c_loop", "Stuck", function() while true do end end)
           navi.register_widget("d_type", "Odd", function() return { { type = "hologram" } } end)"#,
    )]);
    let widgets = bot.admin.widgets().unwrap();
    assert_eq!(widgets[0].blocks, [WidgetBlock::Stat { label: "n".into(), value: "3".into() }]);
    assert!(widgets[0].error.is_none());
    for (i, text) in [(1, "nope"), (2, "took longer"), (3, "hologram")] {
        assert!(widgets[i].error.as_ref().unwrap().contains(text), "{:?}", widgets[i].error);
    }
    assert_eq!(bot.lua("1 + 1"), "2"); // the engine still works
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_discord_ids_are_ignored() {
    let bot = bot(&[]);
    for code in [
        "navi.say_sync('0', 'hi')",
        "navi.say_sync('', 'hi')",
        "navi.send_message_sync('abc', { title = 'x' })",
        "navi.get_member('0', '0')",
        "navi.create_thread('0', 'name')",
    ] {
        assert_eq!(bot.lua(code), "nil", "{code}");
    }
    assert_eq!(bot.lua("'alive'"), "alive");
}

#[tokio::test(flavor = "multi_thread")]
async fn json_encoding_survives_circular_tables() {
    let bot = bot(&[]);
    assert!(bot.lua("(function() local t = {}; t.t = t; return #navi.json.encode(t) > 0 end)()") == "true");
}

#[tokio::test(flavor = "multi_thread")]
async fn database_editor_leaves_settings_alone() {
    let bot = bot(&[("shop", SETTINGS)]);
    bot.lua("navi.db.set('xp:1', 5)");
    assert!(bot.admin.db_write("config:shop:price", Some("1")).is_err());
    assert!(bot.admin.db_write("missing", Some("1")).is_err());
    bot.admin.db_write("xp:1", Some("6")).unwrap();
    assert_eq!(bot.admin.db_page("XP:", 0, 50).unwrap().rows, [("xp:1".to_string(), "6".to_string())]);
    bot.admin.db_write("xp:1", None).unwrap();
    assert_eq!(bot.admin.db_page("xp:", 0, 50).unwrap().total, 0);
    assert!(bot.admin.backup().unwrap().starts_with(b"SQLite format 3"));
}

#[test]
fn plugin_ids_cannot_leave_the_plugins_folder() {
    for bad in ["", "../x", "a/b", "a\\b", ".env", "a.lua", "a b"] {
        assert!(!valid_plugin_id(bad), "{bad}");
    }
    assert!(valid_plugin_id("reaction_roles-2"));
}

#[test]
fn role_counts_add_up() {
    let mut state = DiscordState::default();
    state.member_roles.insert("1".into(), vec!["a".into(), "b".into()]);
    state.member_roles.insert("2".into(), vec!["a".into()]);
    let counts = state.role_counts();
    assert_eq!((counts["a"], counts["b"]), (2, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn shipped_plugins_load_and_draw() {
    let sources: Vec<(String, String)> = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "lua"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().into(), std::fs::read_to_string(p).unwrap()))
        .collect();
    let plugins: Vec<_> = sources.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut bot = bot(&plugins);
    for p in bot.admin.report().plugins {
        assert_eq!(p.state, PluginState::Loaded, "{}", p.id);
    }
    // Earn enough XP and money to have something to show
    bot.lua("navi.db.set('leveling:xp:42', 250)");
    bot.lua(
        "on_message({ content = 'hi', author = 'x', author_id = 42, author_bot = false, channel_id = '5', \
         message_id = 1, guild_id = '6', member_roles = {}, mentions = {}, attachments = {} })",
    );
    assert_eq!(bot.lua("navi.db.get('leveling:xp:42')"), "265");
    assert_eq!(bot.lua("navi.db.get('stats:total_messages')"), "1");
    for w in bot.admin.widgets().unwrap() {
        assert_eq!(w.error, None, "{}", w.id);
        assert!(!w.blocks.is_empty(), "{}", w.id);
    }
    while let Ok(event) = bot.events.try_recv() {
        if let BotEvent::Log(LogLevel::Error, text) = event {
            panic!("a shipped plugin logged an error: {text}");
        }
    }
}
