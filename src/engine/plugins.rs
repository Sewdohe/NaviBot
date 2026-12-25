use mlua::prelude::*;
use poise::serenity_prelude as serenity;
use serenity::{CreateCommand, CreateCommandOption};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use crate::types::{CommandInfo, CommandOption, ConfigRegistry, Error, IntervalRegistry, LoadReport, PluginState, PluginStatus};

/// Scan a plugin's source for `navi.depends_on("name")` calls and return the
/// list of dependency plugin stems declared at the top of the file.
fn extract_deps(code: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let mut remaining = code;
    while let Some(idx) = remaining.find("navi.depends_on(") {
        let after = &remaining[idx + "navi.depends_on(".len()..];
        let trimmed = after.trim_start();
        if let Some(q) = trimmed.chars().next() {
            if q == '"' || q == '\'' {
                let inner = &trimmed[1..];
                if let Some(end) = inner.find(q) {
                    deps.push(inner[..end].to_string());
                }
            }
        }
        remaining = &remaining[idx + 1..];
    }
    deps
}

fn visit_plugin(
    stem: &str,
    deps: &HashMap<String, Vec<String>>,
    paths: &HashMap<String, PathBuf>,
    visited: &mut HashSet<String>,
    sorted: &mut Vec<PathBuf>,
) {
    if visited.contains(stem) {
        return;
    }
    visited.insert(stem.to_string());
    if let Some(plugin_deps) = deps.get(stem) {
        for dep in plugin_deps.clone() {
            visit_plugin(&dep, deps, paths, visited, sorted);
        }
    }
    if let Some(path) = paths.get(stem) {
        sorted.push(path.clone());
    }
}

/// Topologically sort plugin files so that declared dependencies load first.
/// Files with no ordering constraint keep the order they were given in.
fn topo_sort(files: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut stems: Vec<String> = Vec::new();
    let mut stem_to_path: HashMap<String, PathBuf> = HashMap::new();
    let mut stem_to_deps: HashMap<String, Vec<String>> = HashMap::new();

    for path in files {
        let stem = file_stem(&path);
        let deps = std::fs::read_to_string(&path)
            .map(|code| extract_deps(&code))
            .unwrap_or_default();
        stem_to_deps.insert(stem.clone(), deps);
        stem_to_path.insert(stem.clone(), path);
        stems.push(stem);
    }

    let mut sorted = Vec::new();
    let mut visited = HashSet::new();
    for stem in &stems {
        visit_plugin(stem, &stem_to_deps, &stem_to_path, &mut visited, &mut sorted);
    }
    sorted
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string()
}

fn disabled_file(dir: &Path) -> PathBuf {
    dir.join(".disabled.json")
}

/// Plugins that are installed but switched off.
pub fn read_disabled(dir: &Path) -> HashSet<String> {
    std::fs::read_to_string(disabled_file(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn write_disabled(dir: &Path, disabled: &HashSet<String>) -> std::io::Result<()> {
    let mut ids: Vec<&String> = disabled.iter().collect();
    ids.sort();
    std::fs::write(disabled_file(dir), serde_json::to_string_pretty(&ids)?)
}

/// Clear everything plugins registered, so commands, configs and widgets from a
/// removed or disabled plugin don't survive a reload.
fn reset_registrations(lua: &Lua, configs: &ConfigRegistry) -> LuaResult<()> {
    let navi: LuaTable = lua.globals().get("navi")?;
    for table in ["listeners", "slash_commands", "autocomplete_handlers", "_widgets"] {
        navi.set(table, lua.create_table()?)?;
    }
    // "permissions" is registered by the engine itself, not by a plugin.
    configs.lock().unwrap().retain(|name, _| name == "permissions");

    for (name, code) in [
        ("core:events", include_str!("../../core/events.lua")),
        ("core:components", include_str!("../../core/components.lua")),
        ("core:modals", include_str!("../../core/modals.lua")),
    ] {
        lua.load(code).set_name(name).exec()?;
    }
    // Snapshot the core on_message dispatcher so we can detect plugins that overwrite it
    lua.load("_navi_core_on_message = on_message").exec()
}

pub fn load_plugins(
    lua: &Lua,
    dir: &Path,
    interval_registry: &IntervalRegistry,
    configs: &ConfigRegistry,
) -> LoadReport {
    // Cancel all running intervals before reloading
    for (_, cancel_tx) in interval_registry.lock().unwrap().drain() {
        let _ = cancel_tx.send(true);
    }

    let mut report = LoadReport::default();
    if let Err(e) = reset_registrations(lua, configs) {
        report.problem = Some(format!("Failed to reset the engine: {}", e));
        return report;
    }

    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            report.problem = Some(format!("'{}/' folder not found!", dir.display()));
            return report;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("lua"))
        .collect();
    files.sort();

    let disabled = read_disabled(dir);

    for path in topo_sort(files) {
        let id = file_stem(&path);
        let state = if disabled.contains(&id) {
            PluginState::Disabled
        } else {
            match run_plugin(lua, &path, &id) {
                Ok(()) => PluginState::Loaded,
                Err(e) => PluginState::Failed(e.to_string()),
            }
        };
        report.plugins.push(PluginStatus { id, state });
    }
    let _ = lua
        .globals()
        .get::<_, LuaTable>("navi")
        .and_then(|navi| navi.set("_current_plugin", LuaValue::Nil));

    report
}

/// Run one plugin file. An error here only affects this plugin.
fn run_plugin(lua: &Lua, path: &Path, id: &str) -> Result<(), Error> {
    let code = std::fs::read_to_string(path)?;
    // Lets create_slash and register_widget tag what they register
    let navi: LuaTable = lua.globals().get("navi")?;
    navi.set("_current_plugin", id)?;

    // Fixed chunk name: navi.db and navi.log read the plugin name back out of it
    let result = lua.load(&code).set_name(format!("plugins/{}.lua", id)).exec();

    let overwritten: bool = lua
        .load("return on_message ~= _navi_core_on_message")
        .eval()
        .unwrap_or(false);
    if overwritten {
        crate::log::warn(format!(
            "[{}.lua] overwrote global on_message — use navi.register() instead. Restoring core dispatcher.",
            id
        ));
        lua.load("on_message = _navi_core_on_message").exec()?;
    }
    result.map_err(Into::into)
}

fn option_type_from_str(s: &str) -> serenity::CommandOptionType {
    match s {
        "string" => serenity::CommandOptionType::String,
        "integer" => serenity::CommandOptionType::Integer,
        "boolean" => serenity::CommandOptionType::Boolean,
        "user" => serenity::CommandOptionType::User,
        "channel" => serenity::CommandOptionType::Channel,
        "role" => serenity::CommandOptionType::Role,
        "number" => serenity::CommandOptionType::Number,
        _ => serenity::CommandOptionType::String,
    }
}

pub fn read_slash_commands(lua: &Lua) -> Result<Vec<CreateCommand>, Error> {
    let navi: LuaTable = lua.globals().get("navi")?;
    let slash_cmds: LuaTable = match navi.get("slash_commands") {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };

    // Group commands by their originating plugin
    let mut plugin_groups: HashMap<String, Vec<(String, LuaTable)>> = HashMap::new();

    for pair in slash_cmds.pairs::<String, LuaTable>() {
        let (name, data) = pair?;
        let plugin: String = data
            .get("_plugin")
            .unwrap_or_else(|_| "unknown".to_string());
        plugin_groups.entry(plugin).or_default().push((name, data));
    }

    // Lua table order is random; sort so uploads are the same every time
    let mut plugin_groups: Vec<_> = plugin_groups.into_iter().collect();
    plugin_groups.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, cmds) in &mut plugin_groups {
        cmds.sort_by(|a, b| a.0.cmp(&b.0));
    }

    let mut commands = Vec::new();

    for (plugin_name, cmds) in plugin_groups {
        if cmds.len() == 1 {
            // Single command — register as a flat top-level command
            let (name, data) = cmds.into_iter().next().unwrap();
            let desc: String = data.get("description")?;
            let mut command = CreateCommand::new(name).description(desc);

            if let Ok(options) = data.get::<_, Vec<LuaTable>>("options") {
                for opt in options {
                    let oname: String = opt.get("name")?;
                    let odesc: String = opt.get("description")?;
                    let type_str: String = opt.get("type")?;
                    let required: bool = opt.get("required").unwrap_or(false);
                    let autocomplete: bool = opt.get("autocomplete").unwrap_or(false);
                    let kind = option_type_from_str(&type_str);
                    command = command.add_option(
                        CreateCommandOption::new(kind, oname, odesc)
                            .required(required)
                            .set_autocomplete(autocomplete),
                    );
                }
            }
            commands.push(command);
        } else {
            // Multiple commands — group them under the plugin name as subcommands
            let group_desc = format!(
                "{} commands",
                plugin_name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default()
                    + &plugin_name[plugin_name.char_indices().nth(1).map_or(0, |(i, _)| i)..]
            );
            let mut group_cmd = CreateCommand::new(&plugin_name).description(group_desc);

            for (name, data) in cmds {
                let desc: String = data.get("description")?;
                let mut subcmd = CreateCommandOption::new(
                    serenity::CommandOptionType::SubCommand,
                    name,
                    desc,
                );

                if let Ok(options) = data.get::<_, Vec<LuaTable>>("options") {
                    for opt in options {
                        let oname: String = opt.get("name")?;
                        let odesc: String = opt.get("description")?;
                        let type_str: String = opt.get("type")?;
                        let required: bool = opt.get("required").unwrap_or(false);
                        let autocomplete: bool = opt.get("autocomplete").unwrap_or(false);
                        let kind = option_type_from_str(&type_str);
                        subcmd = subcmd.add_sub_option(
                            CreateCommandOption::new(kind, oname, odesc)
                                .required(required)
                                .set_autocomplete(autocomplete),
                        );
                    }
                }

                group_cmd = group_cmd.add_option(subcmd);
            }

            commands.push(group_cmd);
        }
    }

    Ok(commands)
}

pub async fn upload_slash_commands(
    http: &serenity::Http,
    commands: Vec<CreateCommand>,
) -> Result<String, Error> {
    let guilds = http.get_guilds(None, None).await?;
    let count = guilds.len();

    for guild in guilds {
        guild.id.set_commands(http, commands.clone()).await?;
    }

    Ok(format!("✅ Synced slash commands to {} guilds.", count))
}

/// Every registered slash command, as shown to users.
pub fn list_commands(lua: &Lua) -> LuaResult<Vec<CommandInfo>> {
    let navi: LuaTable = lua.globals().get("navi")?;
    let slash_cmds: LuaTable = navi.get("slash_commands")?;
    let mut out = Vec::new();
    for pair in slash_cmds.pairs::<String, LuaTable>() {
        let (name, data) = pair?;
        let options = data
            .get::<_, Vec<LuaTable>>("options")
            .unwrap_or_default()
            .into_iter()
            .map(|o| CommandOption {
                name: o.get("name").unwrap_or_default(),
                description: o.get("description").unwrap_or_default(),
                kind: o.get("type").unwrap_or_default(),
                required: o.get("required").unwrap_or(false),
            })
            .collect();
        out.push(CommandInfo {
            plugin: data.get("_plugin").unwrap_or_default(),
            description: data.get("description").unwrap_or_default(),
            usage: name,
            options,
        });
    }
    out.sort_by(|a, b| (&a.plugin, &a.usage).cmp(&(&b.plugin, &b.usage)));

    // Plugins with 2+ commands are uploaded as `/plugin command`
    let mut per_plugin: HashMap<String, usize> = HashMap::new();
    for c in &out {
        *per_plugin.entry(c.plugin.clone()).or_default() += 1;
    }
    for c in &mut out {
        c.usage = if per_plugin[&c.plugin] > 1 {
            format!("/{} {}", c.plugin, c.usage)
        } else {
            format!("/{}", c.usage)
        };
    }
    Ok(out)
}
