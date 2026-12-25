use mlua::prelude::*;
use poise::serenity_prelude as serenity;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use super::util::parse_id;
use crate::types::{BotEvent, LogLevel, SharedDiscordState};

pub fn register(
    lua: &Lua,
    navi: &LuaTable,
    http: &Arc<serenity::Http>,
    tui_tx: UnboundedSender<BotEvent>,
    discord_state: SharedDiscordState,
) -> LuaResult<()> {
    // --- CREATE CHANNEL ---
    let http_channel = http.clone();
    navi.set(
        "create_channel",
        lua.create_function(
            move |_, (guild_id, name, options): (String, String, mlua::Table)| {
                let http = http_channel.clone();

                let category_id: Option<String> = options.get("category_id").unwrap_or(None);
                let user_id: Option<String> = options.get("user_id").unwrap_or(None);
                let role_id: Option<String> = options.get("role_id").unwrap_or(None);
                let welcome_message: Option<String> =
                    options.get("welcome_message").unwrap_or(None);
                let close_button: Option<bool> = options.get("close_button").unwrap_or(None);

                tokio::spawn(async move {
                    use poise::serenity_prelude as serenity;
                    let Some(gid) = parse_id::<serenity::GuildId>("create_channel", "guild", &guild_id) else { return };

                    let mut builder =
                        serenity::CreateChannel::new(&name).kind(serenity::ChannelType::Text);

                    if let Some(cid_str) = category_id {
                        if let Ok(cid) = cid_str.parse::<std::num::NonZeroU64>() {
                            builder = builder.category(serenity::ChannelId::from(cid));
                        }
                    }

                    if user_id.is_some() || role_id.is_some() {
                        let everyone_id = serenity::RoleId::new(gid.get());
                        let mut perms = vec![serenity::PermissionOverwrite {
                            allow: serenity::Permissions::empty(),
                            deny: serenity::Permissions::VIEW_CHANNEL,
                            kind: serenity::PermissionOverwriteType::Role(everyone_id),
                        }];

                        if let Some(uid_str) = user_id {
                            if let Ok(uid) = uid_str.parse::<std::num::NonZeroU64>() {
                                perms.push(serenity::PermissionOverwrite {
                                    allow: serenity::Permissions::VIEW_CHANNEL
                                        | serenity::Permissions::SEND_MESSAGES,
                                    deny: serenity::Permissions::empty(),
                                    kind: serenity::PermissionOverwriteType::Member(
                                        serenity::UserId::from(uid),
                                    ),
                                });
                            }
                        }

                        if let Some(rid_str) = role_id {
                            if let Ok(rid) = rid_str.parse::<std::num::NonZeroU64>() {
                                perms.push(serenity::PermissionOverwrite {
                                    allow: serenity::Permissions::VIEW_CHANNEL
                                        | serenity::Permissions::SEND_MESSAGES,
                                    deny: serenity::Permissions::empty(),
                                    kind: serenity::PermissionOverwriteType::Role(
                                        serenity::RoleId::from(rid),
                                    ),
                                });
                            }
                        }

                        builder = builder.permissions(perms);
                    }

                    let created = gid.create_channel(&http, builder).await;
                    if let Err(e) = &created {
                        crate::log::error(format!("[navi.create_channel] {e}"));
                    }
                    if let Ok(channel) = created {
                        if let Some(msg_text) = welcome_message {
                            let mut msg = serenity::CreateMessage::new().content(msg_text);

                            if close_button.unwrap_or(false) {
                                let action_row = serenity::CreateActionRow::Buttons(vec![
                                    serenity::CreateButton::new("btn_close_ticket")
                                        .label("🔒 Close Ticket")
                                        .style(serenity::ButtonStyle::Danger),
                                ]);
                                msg = msg.components(vec![action_row]);
                            }

                            let _ = channel.id.send_message(&http, msg).await;
                        }
                    }
                });
                Ok(())
            },
        )?,
    )?;

    // --- CREATE THREAD ---
    let http_thread = http.clone();
    navi.set(
        "create_thread",
        lua.create_function(
            move |lua, (channel_id, name, options): (String, String, Option<mlua::Table>)| {
                let http = http_thread.clone();

                let message_id: Option<String> = options.as_ref().and_then(|o| o.get("message_id").ok()).flatten();
                let private: bool = options.as_ref().and_then(|o| o.get("private").ok()).flatten().unwrap_or(false);
                let auto_archive: u16 = options.as_ref().and_then(|o| o.get("auto_archive").ok()).flatten().unwrap_or(1440);

                let Some(c_id) = parse_id::<serenity::ChannelId>("create_thread", "channel", &channel_id) else { return Ok(mlua::Value::Nil) };
                let m_id = match message_id {
                    Some(raw) => match parse_id::<serenity::MessageId>("create_thread", "message", &raw) {
                        Some(id) => Some(id),
                        None => return Ok(mlua::Value::Nil),
                    },
                    None => None,
                };
                let result = tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async move {

                        let kind = if private {
                            serenity::ChannelType::PrivateThread
                        } else {
                            serenity::ChannelType::PublicThread
                        };

                        let archive = match auto_archive {
                            60   => serenity::AutoArchiveDuration::OneHour,
                            4320 => serenity::AutoArchiveDuration::ThreeDays,
                            10080 => serenity::AutoArchiveDuration::OneWeek,
                            _    => serenity::AutoArchiveDuration::OneDay,
                        };

                        let builder = serenity::CreateThread::new(&name)
                            .kind(kind)
                            .auto_archive_duration(archive);

                        if let Some(m_id) = m_id {
                            c_id.create_thread_from_message(&http, m_id, builder).await
                        } else {
                            c_id.create_thread(&http, builder).await
                        }
                    })
                });

                match result {
                    Ok(thread) => Ok(mlua::Value::String(lua.create_string(thread.id.get().to_string())?)),
                    Err(e) => {
                        crate::log::error(format!("[navi.create_thread] {e}"));
                        Ok(mlua::Value::Nil)
                    }
                }
            },
        )?,
    )?;

    // --- DELETE CHANNEL ---
    let http_del = http.clone();
    navi.set(
        "delete_channel",
        lua.create_function(move |_, channel_id: String| {
            let http = http_del.clone();
            tokio::spawn(async move {
                use poise::serenity_prelude as serenity;
                let Some(cid) = parse_id::<serenity::ChannelId>("delete_channel", "channel", &channel_id) else { return };
                if let Err(e) = cid.delete(&http).await {
                    crate::log::error(format!("[navi.delete_channel] {e}"));
                }
            });
            Ok(())
        })?,
    )?;

    // --- ADD ROLE ---
    let http_add_role = http.clone();
    let tx_add_role = tui_tx.clone();
    navi.set(
        "add_role",
        lua.create_function(
            move |_, (guild_id, user_id, role_id): (String, String, String)| {
                let http = http_add_role.clone();
                let tx = tx_add_role.clone();
                tokio::spawn(async move {
                    let Some(g_id) = parse_id::<serenity::GuildId>("add_role", "guild", &guild_id) else { return };
                    let Some(u_id) = parse_id::<serenity::UserId>("add_role", "user", &user_id) else { return };
                    let Some(r_id) = parse_id::<serenity::RoleId>("add_role", "role", &role_id) else { return };

                    if let Err(e) = http.add_member_role(g_id, u_id, r_id, None).await {
                        let _ = tx.send(BotEvent::Log(LogLevel::Error, format!("Failed to add role: {}", e)));
                    }
                });
                Ok(())
            },
        )?,
    )?;

    // --- REMOVE ROLE ---
    let http_remove_role = http.clone();
    let tx_remove_role = tui_tx.clone();
    navi.set(
        "remove_role",
        lua.create_function(
            move |_, (guild_id, user_id, role_id): (String, String, String)| {
                let http = http_remove_role.clone();
                let tx = tx_remove_role.clone();
                tokio::spawn(async move {
                    let Some(g_id) = parse_id::<serenity::GuildId>("remove_role", "guild", &guild_id) else { return };
                    let Some(u_id) = parse_id::<serenity::UserId>("remove_role", "user", &user_id) else { return };
                    let Some(r_id) = parse_id::<serenity::RoleId>("remove_role", "role", &role_id) else { return };

                    if let Err(e) = http.remove_member_role(g_id, u_id, r_id, None).await {
                        let _ = tx.send(BotEvent::Log(LogLevel::Error, format!("Failed to remove role: {}", e)));
                    }
                });
                Ok(())
            },
        )?,
    )?;

    // --- KICK ---
    let http_kick = http.clone();
    navi.set("kick", lua.create_function(move |_, (guild_id, user_id, reason): (String, String, Option<String>)| {
        let http = http_kick.clone();
        tokio::spawn(async move {
            let Some(g_id) = parse_id::<serenity::GuildId>("kick", "guild", &guild_id) else { return };
            let Some(u_id) = parse_id::<serenity::UserId>("kick", "user", &user_id) else { return };
            if let Err(e) = http.kick_member(g_id, u_id, reason.as_deref()).await {
                crate::log::error(format!("[navi.kick] {e}"));
            }
        });
        Ok(())
    })?)?;

    // --- BAN ---
    let http_ban = http.clone();
    navi.set("ban", lua.create_function(move |_, (guild_id, user_id, dmd, reason): (String, String, u8, Option<String>)| {
        let http = http_ban.clone();
        tokio::spawn(async move {
            let Some(g_id) = parse_id::<serenity::GuildId>("ban", "guild", &guild_id) else { return };
            let Some(u_id) = parse_id::<serenity::UserId>("ban", "user", &user_id) else { return };
            if let Err(e) = http.ban_user(g_id, u_id, dmd, reason.as_deref()).await {
                crate::log::error(format!("[navi.ban] {e}"));
            }
        });
        Ok(())
    })?)?;

    // --- UNBAN ---
    let http_unban = http.clone();
    navi.set("unban", lua.create_function(move |_, (guild_id, user_id): (String, String)| {
        let http = http_unban.clone();
        tokio::spawn(async move {
            let Some(g_id) = parse_id::<serenity::GuildId>("unban", "guild", &guild_id) else { return };
            let Some(u_id) = parse_id::<serenity::UserId>("unban", "user", &user_id) else { return };
            if let Err(e) = http.remove_ban(g_id, u_id, None).await {
                crate::log::error(format!("[navi.unban] {e}"));
            }
        });
        Ok(())
    })?)?;

    // --- TIMEOUT ---
    let http_timeout = http.clone();
    navi.set("timeout", lua.create_function(move |_, (guild_id, user_id, secs): (String, String, u64)| {
        let http = http_timeout.clone();
        tokio::spawn(async move {
            let Some(g_id) = parse_id::<serenity::GuildId>("timeout", "guild", &guild_id) else { return };
            let Some(u_id) = parse_id::<serenity::UserId>("timeout", "user", &user_id) else { return };
            let edit = if secs == 0 {
                serenity::EditMember::new().enable_communication()
            } else {
                let until_ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + secs;
                let ts = serenity::Timestamp::from_unix_timestamp(until_ts as i64)
                    .unwrap_or(serenity::Timestamp::now());
                serenity::EditMember::new().disable_communication_until(ts.to_string())
            };
            if let Err(e) = g_id.edit_member(&http, u_id, edit).await {
                crate::log::error(format!("[navi.timeout] {e}"));
            }
        });
        Ok(())
    })?)?;

    // --- GET MEMBER ---
    let http_get_member = http.clone();
    navi.set("get_member", lua.create_function(move |lua, (guild_id, user_id): (String, String)| {
        let http = http_get_member.clone();
        let Some(g_id) = parse_id::<serenity::GuildId>("get_member", "guild", &guild_id) else { return Ok(mlua::Value::Nil) };
        let Some(u_id) = parse_id::<serenity::UserId>("get_member", "user", &user_id) else { return Ok(mlua::Value::Nil) };
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async move {
                g_id.member(&http, u_id).await
            })
        });
        match result {
            Ok(member) => {
                let t = lua.create_table()?;
                t.set("user_id", member.user.id.get().to_string())?;
                t.set("username", member.user.name.clone())?;
                t.set("display_name", member.display_name().to_string())?;
                t.set("nickname", member.nick.clone())?;
                t.set("joined_at", member.joined_at.map(|ts| ts.to_string()))?;
                let roles = lua.create_table()?;
                for (i, r) in member.roles.iter().enumerate() {
                    roles.set(i + 1, r.get().to_string())?;
                }
                t.set("roles", roles)?;
                Ok(mlua::Value::Table(t))
            }
            Err(_) => Ok(mlua::Value::Nil),
        }
    })?)?;

    // --- DISCORD CACHE BINDINGS ---
    // { {id, name, count}, ... } sorted by most members first
    let state_counts = discord_state.clone();
    navi.set("get_role_counts", lua.create_function(move |lua, ()| {
        let state = state_counts.lock().unwrap();
        let counts = state.role_counts();
        let mut roles: Vec<_> = state
            .roles
            .iter()
            .filter(|r| r.name != "@everyone")
            .map(|r| (counts.get(&r.id).copied().unwrap_or(0), r))
            .collect();
        roles.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let out = lua.create_table()?;
        for (count, role) in roles {
            let row = lua.create_table()?;
            row.set("id", role.id.as_str())?;
            row.set("name", role.name.as_str())?;
            row.set("count", count)?;
            out.push(row)?;
        }
        Ok(out)
    })?)?;

    let state_names = discord_state.clone();
    navi.set("get_username", lua.create_function(move |_, user_id: String| {
        let name = state_names.lock().unwrap().usernames.get(&user_id).cloned();
        Ok(name.unwrap_or(user_id))
    })?)?;

    let state_roles = discord_state.clone();
    navi.set(
        "get_roles",
        lua.create_function(move |lua, _guild_id: mlua::Value| {
            let state = state_roles.lock().unwrap();
            let result = lua.create_table()?;
            for (i, role) in state.roles.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("id", role.id.clone())?;
                t.set("name", role.name.clone())?;
                let color_t = lua.create_table()?;
                color_t.set(1, role.color.0)?;
                color_t.set(2, role.color.1)?;
                color_t.set(3, role.color.2)?;
                t.set("color", color_t)?;
                result.set(i + 1, t)?;
            }
            Ok(result)
        })?,
    )?;

    let state_channels = discord_state.clone();
    navi.set(
        "get_channels",
        lua.create_function(move |lua, _guild_id: mlua::Value| {
            let state = state_channels.lock().unwrap();
            let result = lua.create_table()?;
            for (i, (id, name)) in state.channels.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("id", id.clone())?;
                t.set("name", name.clone())?;
                result.set(i + 1, t)?;
            }
            Ok(result)
        })?,
    )?;

    Ok(())
}
