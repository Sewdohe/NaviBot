use mlua::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use rusqlite::{Connection, OptionalExtension};
use tokio::sync::mpsc::UnboundedSender;
use crate::types::{
    BotEvent, LogLevel, ConfigField, ConfigItemSchema, ConfigRegistry, ConfigType, PluginSchema,
};

pub fn register(
    lua: &Lua,
    navi: &LuaTable,
    db: Arc<Mutex<Connection>>,
    config_registry: ConfigRegistry,
    tui_tx: UnboundedSender<BotEvent>,
) -> LuaResult<()> {
    let registry_for_lua = config_registry.clone();
    let db_for_config = db.clone();
    let tx_config = tui_tx.clone();

    navi.set(
        "register_config",
        lua.create_function(move |lua_inner, (plugin_name, schema): (String, mlua::Table)| {
            let mut fields = Vec::new();

            for pair in schema.pairs::<mlua::Integer, mlua::Table>() {
                let (_, field_table) = pair?;

                let key: String = field_table.get("key")?;
                let name: String = field_table.get("name").unwrap_or_else(|_| key.clone());
                let description: String = field_table.get("description").unwrap_or_default();
                let type_str: String = field_table
                    .get("type")
                    .unwrap_or_else(|_| "string".to_string());

                let default_value: String = match field_table.get::<_, mlua::Value>("default") {
                    Ok(mlua::Value::String(s)) => s.to_str()?.to_string(),
                    Ok(mlua::Value::Integer(i)) => i.to_string(),
                    Ok(mlua::Value::Number(n)) => n.to_string(),
                    Ok(mlua::Value::Boolean(b)) => b.to_string(),
                    _ => "".to_string(),
                };

                let field_type = match type_str.as_str() {
                    "number" => ConfigType::Number,
                    "boolean" => ConfigType::Boolean,
                    "channel" => ConfigType::Channel,
                    "role" => ConfigType::Role,
                    "category" => ConfigType::Category,
                    "list" => ConfigType::List,
                    "enum" => ConfigType::Enum,
                    _ => ConfigType::String,
                };

                let enum_options: Vec<String> = if field_type == ConfigType::Enum {
                    match field_table.get::<_, mlua::Table>("options") {
                        Ok(t) => t.pairs::<mlua::Integer, mlua::Value>()
                            .filter_map(|p| p.ok())
                            .filter_map(|(_, v)| match v {
                                mlua::Value::String(s) => Some(s.to_str().unwrap_or("").to_string()),
                                _ => None,
                            })
                            .collect(),
                        Err(_) => vec![],
                    }
                } else {
                    vec![]
                };

                // Parse item_schema for List fields
                let item_schema: Vec<ConfigItemSchema> = if field_type == ConfigType::List {
                    let schema_table: mlua::Table = field_table
                        .get("item_schema")
                        .unwrap_or_else(|_| lua_inner.create_table().unwrap());
                    schema_table
                        .pairs::<mlua::Integer, mlua::Table>()
                        .filter_map(|p| p.ok())
                        .map(|(_, t)| {
                            let sub_key: String = t.get("key").unwrap_or_default();
                            let sub_name: String =
                                t.get("name").unwrap_or_else(|_| sub_key.clone());
                            let sub_type_str: String =
                                t.get("type").unwrap_or_else(|_| "string".into());
                            let sub_type = match sub_type_str.as_str() {
                                "number" => ConfigType::Number,
                                "boolean" => ConfigType::Boolean,
                                "channel" => ConfigType::Channel,
                                "role" => ConfigType::Role,
                                "category" => ConfigType::Category,
                                "enum" => ConfigType::Enum,
                                _ => ConfigType::String,
                            };
                            let sub_enum_options: Vec<String> = if sub_type == ConfigType::Enum {
                                match t.get::<_, mlua::Table>("options") {
                                    Ok(opts) => opts.pairs::<mlua::Integer, mlua::Value>()
                                        .filter_map(|p| p.ok())
                                        .filter_map(|(_, v)| match v {
                                            mlua::Value::String(s) => Some(s.to_str().unwrap_or("").to_string()),
                                            _ => None,
                                        })
                                        .collect(),
                                    Err(_) => vec![],
                                }
                            } else {
                                vec![]
                            };
                            ConfigItemSchema {
                                key: sub_key,
                                name: sub_name,
                                field_type: sub_type,
                                enum_options: sub_enum_options,
                            }
                        })
                        .collect()
                } else {
                    vec![]
                };

                // Load existing list items from DB for List fields
                let list_items: Vec<HashMap<String, String>> = if field_type == ConfigType::List {
                    let count_key = format!("config:{}:{}:_count", plugin_name, key);
                    let count: usize = if let Ok(conn) = db_for_config.lock() {
                        conn.query_row(
                            "SELECT value FROM kv_store WHERE key = ?1",
                            [&count_key],
                            |row| row.get::<_, String>(0),
                        )
                        .optional()
                        .unwrap_or(None)
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0)
                    } else {
                        0
                    };

                    (0..count)
                        .filter_map(|i| {
                            let item_key = format!("config:{}:{}:{}", plugin_name, key, i);
                            if let Ok(conn) = db_for_config.lock() {
                                conn.query_row(
                                    "SELECT value FROM kv_store WHERE key = ?1",
                                    [&item_key],
                                    |row| row.get::<_, String>(0),
                                )
                                .optional()
                                .ok()
                                .flatten()
                                .and_then(|json| {
                                    serde_json::from_str::<HashMap<String, String>>(&json).ok()
                                })
                            } else {
                                None
                            }
                        })
                        .collect()
                } else {
                    vec![]
                };

                // DIRECT SQLITE ACCESS - Safely read from the database to see if a value exists
                // (only for scalar fields; List fields use list_items above)
                let final_value = if field_type != ConfigType::List {
                    let db_key = format!("config:{}:{}", plugin_name, key);
                    let actual_value: Option<String> = if let Ok(conn) = db_for_config.lock() {
                        conn.query_row(
                            "SELECT value FROM kv_store WHERE key = ?1",
                            [&db_key],
                            |row| row.get::<_, String>(0),
                        )
                        .optional()
                        .unwrap_or(None)
                    } else {
                        None
                    };

                    if let Some(val) = actual_value {
                        val
                    } else {
                        if let Ok(conn) = db_for_config.lock() {
                            let _ = conn.execute(
                                "INSERT OR REPLACE INTO kv_store (key, value) VALUES (?1, ?2)",
                                (&db_key, &default_value),
                            );
                        }
                        default_value.clone()
                    }
                } else {
                    String::new()
                };

                fields.push(ConfigField {
                    key: key.clone(),
                    name,
                    description,
                    field_type,
                    default_value: final_value,
                    item_schema,
                    list_items,
                    enum_options,
                });
            }

            let plugin_schema = PluginSchema { fields };

            {
                let mut registry = registry_for_lua.lock().unwrap();
                registry.insert(plugin_name.clone(), plugin_schema);
            }

            let _ = tx_config.send(BotEvent::Log(
                LogLevel::Info,
                format!("Registered config schema for plugin: {}", plugin_name),
            ));

            Ok(())
        })?,
    )?;

    Ok(())
}

// ------------------------------------------------------------------
// Editing configs. The TUI and the web panel both go through these.

/// Check a value against its field type. Returns the value to store.
pub fn validate(kind: ConfigType, enum_options: &[String], value: &str) -> Result<String, String> {
    let v = value.trim();
    match kind {
        ConfigType::Number if v.is_empty() || v.parse::<f64>().is_ok_and(|n| n.is_finite()) => Ok(v.into()),
        ConfigType::Number => Err(format!("'{}' is not a number", v)),
        ConfigType::Boolean if v == "true" || v == "false" => Ok(v.into()),
        ConfigType::Boolean => Err("must be true or false".into()),
        ConfigType::Channel | ConfigType::Role | ConfigType::Category
            if v.is_empty() || v.parse::<std::num::NonZeroU64>().is_ok() => Ok(v.into()),
        ConfigType::Channel | ConfigType::Role | ConfigType::Category => {
            Err(format!("'{}' is not a Discord ID", v))
        }
        ConfigType::Enum if v.is_empty() || enum_options.iter().any(|o| o == v) => Ok(v.into()),
        ConfigType::Enum => Err(format!("must be one of: {}", enum_options.join(", "))),
        ConfigType::List => Err("lists are edited item by item".into()),
        ConfigType::String => Ok(value.into()),
    }
}

fn put(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO kv_store (key, value) VALUES (?1, ?2)",
        (key, value),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn find<'a>(
    registry: &'a mut HashMap<String, PluginSchema>,
    plugin: &str,
    key: &str,
) -> Result<&'a mut ConfigField, String> {
    registry
        .get_mut(plugin)
        .and_then(|s| s.fields.iter_mut().find(|f| f.key == key))
        .ok_or_else(|| format!("no such setting: {}.{}", plugin, key))
}

pub fn save(
    db: &Mutex<Connection>,
    registry: &ConfigRegistry,
    plugin: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let mut registry = registry.lock().unwrap();
    let field = find(&mut registry, plugin, key)?;
    let value = validate(field.field_type, &field.enum_options, value)
        .map_err(|e| format!("{}: {}", field.name, e))?;
    put(&db.lock().unwrap(), &format!("config:{}:{}", plugin, key), &value)?;
    field.default_value = value;
    Ok(())
}

pub enum ListEdit {
    Append(HashMap<String, String>),
    Update(usize, HashMap<String, String>),
    Delete(usize),
}

/// Apply one change to a list setting. `expected` guards against editing the
/// wrong row when someone else changed the list in the meantime.
pub fn edit_list(
    db: &Mutex<Connection>,
    registry: &ConfigRegistry,
    plugin: &str,
    key: &str,
    edit: ListEdit,
    expected: Option<&HashMap<String, String>>,
) -> Result<(), String> {
    let mut registry = registry.lock().unwrap();
    let field = find(&mut registry, plugin, key)?;
    if field.field_type != ConfigType::List {
        return Err(format!("{} is not a list", field.name));
    }

    let clean = |item: HashMap<String, String>| -> Result<HashMap<String, String>, String> {
        let mut out = HashMap::new();
        for sub in &field.item_schema {
            let raw = item.get(&sub.key).map(String::as_str).unwrap_or("");
            // An untouched toggle is "off"
            let raw = if raw.is_empty() && sub.field_type == ConfigType::Boolean { "false" } else { raw };
            let value = validate(sub.field_type, &sub.enum_options, raw)
                .map_err(|e| format!("{}: {}", sub.name, e))?;
            out.insert(sub.key.clone(), value);
        }
        Ok(out)
    };

    let mut items = field.list_items.clone();
    let row = |i: usize| -> Result<usize, String> {
        match (items.get(i), expected) {
            (None, _) => Err("that item no longer exists".into()),
            (Some(cur), Some(want)) if cur != want => {
                Err("the list changed since you opened it, try again".into())
            }
            _ => Ok(i),
        }
    };
    match edit {
        ListEdit::Append(item) => items.push(clean(item)?),
        ListEdit::Update(i, item) => {
            let i = row(i)?;
            items[i] = clean(item)?;
        }
        ListEdit::Delete(i) => {
            let i = row(i)?;
            items.remove(i);
        }
    }

    // Rewrite the whole list in one transaction so a crash can't leave it half-saved
    let prefix = format!("config:{}:{}", plugin, key);
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for i in items.len()..field.list_items.len() {
        tx.execute("DELETE FROM kv_store WHERE key = ?1", [format!("{}:{}", prefix, i)])
            .map_err(|e| e.to_string())?;
    }
    for (i, item) in items.iter().enumerate() {
        let json = serde_json::to_string(item).map_err(|e| e.to_string())?;
        put(&tx, &format!("{}:{}", prefix, i), &json)?;
    }
    put(&tx, &format!("{}:_count", prefix), &items.len().to_string())?;
    tx.commit().map_err(|e| e.to_string())?;

    field.list_items = items;
    Ok(())
}
