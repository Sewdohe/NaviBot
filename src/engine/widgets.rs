//! Dashboard widgets drawn by plugins, and the TUI's Lua console.

use crate::types::{WidgetBlock, WidgetView};
use mlua::prelude::*;
use mlua::HookTriggers;
use std::time::{Duration, Instant};

const WIDGET_LIMIT: Duration = Duration::from_millis(500);
const CONSOLE_LIMIT: Duration = Duration::from_secs(5);
const MAX_ROWS: usize = 50;

pub fn register(lua: &Lua, navi: &LuaTable) -> LuaResult<()> {
    navi.set("_widgets", lua.create_table()?)?;

    // navi.register_widget(id, title, fn) -> fn returns a list of blocks
    navi.set(
        "register_widget",
        lua.create_function(|lua, (id, title, render): (String, String, LuaFunction)| {
            let navi: LuaTable = lua.globals().get("navi")?;
            let plugin: String = navi.get("_current_plugin").unwrap_or_else(|_| "unknown".into());
            let widget = lua.create_table()?;
            widget.set("title", title)?;
            widget.set("plugin", plugin)?;
            widget.set("render", render)?;
            navi.get::<_, LuaTable>("_widgets")?.set(id, widget)
        })?,
    )
}

/// Run `f`, aborting any Lua code in it that is still going after `limit`.
fn with_limit<T>(lua: &Lua, limit: Duration, f: impl FnOnce() -> LuaResult<T>) -> LuaResult<T> {
    let start = Instant::now();
    lua.set_hook(HookTriggers::new().every_nth_instruction(10_000), move |_, _| {
        if start.elapsed() > limit {
            Err(LuaError::RuntimeError(format!("stopped: took longer than {:?}", limit)))
        } else {
            Ok(())
        }
    });
    let result = f();
    lua.remove_hook();
    result
}

fn text(v: LuaValue) -> String {
    match v {
        LuaValue::Nil => String::new(),
        LuaValue::Number(n) => format!("{:.2}", n).trim_end_matches('0').trim_end_matches('.').into(),
        LuaValue::Integer(i) => i.to_string(),
        LuaValue::Boolean(b) => b.to_string(),
        LuaValue::String(s) => s.to_string_lossy().into_owned(),
        other => other.type_name().into(),
    }
}

fn parse_block(t: LuaTable) -> LuaResult<WidgetBlock> {
    let get = |key: &str| -> LuaResult<String> { Ok(text(t.get(key)?)) };
    let kind: String = t.get("type").unwrap_or_else(|_| "text".into());
    Ok(match kind.as_str() {
        "stat" => WidgetBlock::Stat { label: get("label")?, value: get("value")? },
        "text" => WidgetBlock::Text { text: get("text")? },
        "bar" => WidgetBlock::Bar {
            label: get("label")?,
            value: t.get("value")?,
            max: t.get("max")?,
        },
        "table" => WidgetBlock::Table {
            columns: t.get::<_, Vec<LuaValue>>("columns")?.into_iter().map(text).collect(),
            rows: t
                .get::<_, Vec<Vec<LuaValue>>>("rows")?
                .into_iter()
                .take(MAX_ROWS)
                .map(|row| row.into_iter().map(text).collect())
                .collect(),
        },
        other => return Err(LuaError::RuntimeError(format!("unknown widget block type '{}'", other))),
    })
}

/// Ask every plugin to draw its widgets. A broken widget reports its own error.
pub fn render_widgets(lua: &Lua) -> LuaResult<Vec<WidgetView>> {
    let widgets: LuaTable = lua.globals().get::<_, LuaTable>("navi")?.get("_widgets")?;
    let mut out = Vec::new();
    for pair in widgets.pairs::<String, LuaTable>() {
        let (id, widget) = pair?;
        let blocks = with_limit(lua, WIDGET_LIMIT, || {
            let render: LuaFunction = widget.get("render")?;
            render.call::<_, Vec<LuaTable>>(())?.into_iter().map(parse_block).collect()
        });
        let (blocks, error) = match blocks {
            Ok(blocks) => (blocks, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        out.push(WidgetView {
            id,
            plugin: widget.get("plugin").unwrap_or_default(),
            title: widget.get("title").unwrap_or_default(),
            blocks,
            error,
        });
    }
    out.sort_by(|a, b| (&a.plugin, &a.id).cmp(&(&b.plugin, &b.id)));
    Ok(out)
}

/// One level of a table, e.g. `{ name = "x", list = table }`.
fn describe_table(t: LuaTable) -> String {
    const SHOWN: usize = 40;
    let mut parts: Vec<String> = Vec::new();
    for (k, v) in t.pairs::<LuaValue, LuaValue>().flatten().take(SHOWN + 1) {
        if parts.len() == SHOWN {
            parts.push("…".into());
            break;
        }
        let value = match v {
            LuaValue::String(s) => format!("{:?}", s.to_string_lossy()),
            v => text(v),
        };
        parts.push(match k {
            LuaValue::Integer(_) => value,
            k => format!("{} = {}", text(k), value),
        });
    }
    format!("{{ {} }}", parts.join(", "))
}

/// Evaluate one line of Lua. Expressions print their value, like the `lua` REPL.
pub fn run_console(lua: &Lua, code: &str) -> Result<String, String> {
    with_limit(lua, CONSOLE_LIMIT, || {
        let as_expression = lua
            .load(format!("return {}", code))
            .set_name("console")
            .into_function();
        let function = match as_expression {
            Ok(f) => f,
            Err(_) => lua.load(code).set_name("console").into_function()?,
        };
        function.call::<_, LuaMultiValue>(())
    })
    .map(|values| {
        values
            .into_iter()
            .map(|v| match v {
                LuaValue::Table(t) => describe_table(t),
                LuaValue::Nil => "nil".into(),
                v => text(v),
            })
            .collect::<Vec<_>>()
            .join("  ")
    })
    .map_err(|e| e.to_string())
}
