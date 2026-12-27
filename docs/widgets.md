# Widgets

*Needs a version after v1.2.0.*

Plugins can add panels to the **Home** view of the TUI and the web panel.

## `navi.register_widget(id, title, render)`

- `id` (string): unique across all plugins. Registering the same id again replaces the widget.
- `title` (string): shown in the panel's border.
- `render` (function): returns a list of blocks. It runs about every 5 seconds while someone has the Home view open.

```lua
navi.register_widget("tickets", "Tickets", function()
    local open = tonumber(navi.db.get("tickets:open")) or 0
    return {
        { type = "stat", label = "Open", value = open },
        { type = "bar", label = "Capacity", value = open, max = 50 },
        { type = "table", columns = { "User", "Age" }, rows = { { "moss", "2h" }, { "ferris", "1d" } } },
        { type = "text", text = "Oldest tickets are at the bottom." },
    }
end)
```

| Block | Fields |
|---|---|
| `stat` | `label`, `value` |
| `bar` | `label`, `value`, `max` (numbers) |
| `table` | `columns` (strings), `rows` (lists of values, first 50 shown) |
| `text` | `text` |

If `render` fails, its panel shows the error and the rest keep working. It is stopped after half a second, so read saved data rather than calling Discord or the web from it.

`navi.get_username(user_id)` turns an ID into a name for display. It returns the ID itself if the bot hasn't seen that user yet.
