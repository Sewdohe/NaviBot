use mlua::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use rusqlite::{types::ValueRef, Connection, OptionalExtension};
use super::util::{json_to_lua, lua_to_json};

fn sql_to_lua<'lua>(lua: &'lua Lua, v: ValueRef<'_>) -> LuaResult<mlua::Value<'lua>> {
    Ok(match v {
        ValueRef::Null => mlua::Value::Nil,
        ValueRef::Integer(i) => mlua::Value::Integer(i),
        ValueRef::Real(f) => mlua::Value::Number(f),
        ValueRef::Text(t) | ValueRef::Blob(t) => mlua::Value::String(lua.create_string(t)?),
    })
}

fn sql_to_string(v: Option<ValueRef<'_>>) -> String {
    match v {
        Some(ValueRef::Integer(i)) => i.to_string(),
        Some(ValueRef::Real(f)) => f.to_string(),
        Some(ValueRef::Text(t)) => String::from_utf8_lossy(t).into_owned(),
        _ => String::new(),
    }
}

pub fn register(
    lua: &Lua,
    navi: &LuaTable,
    db: Arc<Mutex<Connection>>,
) -> LuaResult<()> {
    // --- JSON ---
    let json_table = lua.create_table()?;

    json_table.set("decode", lua.create_function(|lua, s: String| {
        let val: serde_json::Value = serde_json::from_str(&s).map_err(LuaError::external)?;
        json_to_lua(lua, val)
    })?)?;

    json_table.set("encode", lua.create_function(|_, val: mlua::Value| {
        let json = lua_to_json(val);
        serde_json::to_string(&json).map_err(LuaError::external)
    })?)?;

    navi.set("json", json_table)?;

    // --- DATABASE QUERYING ---
    let db_conn_query = db.clone();
    navi.set(
        "_db_query_raw",
        lua.create_function(move |lua, sql: String| {
            let conn = db_conn_query.lock().unwrap();

            let mut stmt = conn.prepare(&sql).map_err(mlua::Error::external)?;
            let names: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
            let mut rows = stmt.query([]).map_err(mlua::Error::external)?;

            let result_table = lua.create_table()?;
            let mut i = 0;
            while let Some(row) = rows.next().map_err(mlua::Error::external)? {
                let row_table = lua.create_table()?;
                // Every column by name, so aliases like `SUM(..) AS total` work.
                for (idx, name) in names.iter().enumerate() {
                    let v = row.get_ref(idx).map_err(mlua::Error::external)?;
                    row_table.set(name.as_str(), sql_to_lua(lua, v)?)?;
                }
                // Columns 0 and 1 are always also available as string `key` / `value`.
                row_table.set("key", sql_to_string(row.get_ref(0).ok()))?;
                row_table.set("value", sql_to_string(row.get_ref(1).ok()))?;
                i += 1;
                result_table.set(i, row_table)?;
            }

            Ok(result_table)
        })?,
    )?;

    // --- DB API ---
    let db_conn_set = db.clone();
    navi.set(
        "_db_set_raw",
        lua.create_function(move |_, (key, value): (String, String)| {
            let conn = db_conn_set.lock().unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO kv_store (key, value) VALUES (?1, ?2)",
                (key, value),
            )
            .map_err(mlua::Error::external)?;
            Ok(())
        })?,
    )?;

    let db_conn_del = db.clone();
    navi.set(
        "_db_delete_raw",
        lua.create_function(move |_, key: String| {
            let conn = db_conn_del.lock().unwrap();
            conn.execute("DELETE FROM kv_store WHERE key = ?1", [key])
                .map_err(mlua::Error::external)
        })?,
    )?;

    let db_conn_get = db.clone();
    navi.set(
        "_db_get_raw",
        lua.create_function(move |lua, key: String| {
            let conn = db_conn_get.lock().unwrap();
            let mut stmt = conn
                .prepare("SELECT value FROM kv_store WHERE key = ?1")
                .map_err(mlua::Error::external)?;
            let result: Option<String> = stmt
                .query_row([key], |row| row.get(0))
                .optional()
                .map_err(mlua::Error::external)?;

            match result {
                Some(val) => Ok(mlua::Value::String(lua.create_string(&val)?)),
                None => Ok(mlua::Value::Nil),
            }
        })?,
    )?;

    // JSON decode: string -> Lua table (used by get_list)
    navi.set(
        "_json_decode",
        lua.create_function(|lua, json: String| {
            let map: HashMap<String, String> =
                serde_json::from_str(&json).map_err(mlua::Error::external)?;
            let t = lua.create_table()?;
            for (k, v) in map {
                t.set(k, v)?;
            }
            Ok(t)
        })?,
    )?;

    // Build the Smart Lua Wrapper
    lua.load(
        r#"
        navi.db = {}

        -- Name of the plugin that called into navi.db. Plugin chunks report their
        -- source as [string "plugins/foo.lua"]. Walk up the stack because a Lua
        -- tail call (`return navi.db.get(k)`) drops the direct caller's frame.
        local function calling_plugin()
            for level = 3, 12 do
                local info = debug.getinfo(level, "S")
                if not info then break end
                local plugin = info.short_src:match("([^/\\\"]+)%.lua")
                if plugin then return plugin end
            end
            return "global"
        end

        local function namespaced(key)
            if string.find(key, ":", 1, true) then return key, nil end
            return calling_plugin() .. ":" .. key, "global:" .. key
        end

        function navi.db.set(key, value)
            local full = namespaced(key)
            navi._db_set_raw(full, tostring(value))
        end

        function navi.db.get(key)
            local full, legacy = namespaced(key)
            local value = navi._db_get_raw(full)
            -- Up to v1.2.0 un-prefixed keys were all stored under "global:".
            -- Keep reading those until the plugin writes a new value.
            if value == nil and legacy then value = navi._db_get_raw(legacy) end
            return value
        end

        function navi.db.delete(key)
            local full, legacy = namespaced(key)
            navi._db_delete_raw(full)
            if legacy then navi._db_delete_raw(legacy) end
        end

        -- Rows have every selected column by name, plus `key`/`value` for columns 1 and 2
        function navi.db.query(sql)
            return navi._db_query_raw(sql)
        end

        -- Read all items of a list config field
        -- Keys are stored as config:plugin:key:N in the DB, matching SaveConfig's convention
        function navi.db.get_list(key)
            if not string.find(key, ":", 1, true) then
                key = "config:" .. calling_plugin() .. ":" .. key
            end
            local count = tonumber(navi._db_get_raw(key .. ":_count")) or 0
            local result = {}
            for i = 0, count - 1 do
                local json = navi._db_get_raw(key .. ":" .. i)
                if json then
                    table.insert(result, navi._json_decode(json))
                end
            end
            return result
        end
    "#,
    )
    .exec()?;

    Ok(())
}
