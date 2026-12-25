navi.log.info("Loading Core: Event Bus")

navi._events = {}

-- 1. Listen for an event
navi.on = function(event_name, callback)
  if not navi._events[event_name] then
    navi._events[event_name] = {}
  end
  table.insert(navi._events[event_name], callback)
end

-- 2. Broadcast an event to anyone listening
navi.emit = function(event_name, data)
  local listeners = navi._events[event_name]
  if listeners then
    for _, callback in ipairs(listeners) do
      -- Run safely so one bad plugin doesn't crash the bus
      local success, err = pcall(callback, data)
      if not success then
        navi.log.warn("Event Bus Error (" .. event_name .. "): " .. tostring(err))
      end
    end
  end
end

-- Rust calls this global function when a user joins
function on_member_join(user_id, username, guild_id)
  -- Package the data into a clean table and broadcast it to all plugins
  navi.emit("member_join", {
    user_id = user_id,
    username = username,
    guild_id = guild_id
  })
end

-- Bridges for single-owner Discord callbacks, so any number of plugins can
-- listen with navi.on(...) instead of fighting over one global function.
function on_member_leave(data) navi.emit("member_leave", data) end
function on_message_edit(data) navi.emit("message_edit", data) end
function on_message_delete(data) navi.emit("message_delete", data) end
function on_voice_state_update(data) navi.emit("voice_state_update", data) end
function on_reaction_add(data) navi.emit("reaction_add", data) end
function on_reaction_remove(data) navi.emit("reaction_remove", data) end

-- The bridge for new messages
function on_message(msg)
  -- Support navi.register() listeners
  if navi.listeners then
    for _, listener in ipairs(navi.listeners) do
      local success, err = pcall(listener, msg)
      if not success then
        navi.log.error("Message listener error: " .. tostring(err))
      end
    end
  end
  -- Support navi.on("message", ...) event bus subscribers
  navi.emit("message", msg)
end
