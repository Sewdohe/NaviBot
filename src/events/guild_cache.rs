use crate::types::{BotEvent, Data, Error, GuildInfo, LogLevel};
use poise::serenity_prelude as serenity;

pub async fn handle(guild: &serenity::Guild, data: &Data) -> Result<(), Error> {
    let summary = {
        let mut state = data.discord_state.lock().unwrap();
        let id = guild.id.to_string();
        state.guild_owners.insert(id.clone(), guild.owner_id.to_string());
        state.guilds.insert(id, GuildInfo { name: guild.name.clone(), members: guild.member_count });
        state.member_roles.clear();
        for member in guild.members.values() {
            state.set_member(member);
        }
        state.set_channels_and_roles(guild.channels.values(), guild.roles.values())
    };
    let _ = data.tui_tx.send(BotEvent::Log(LogLevel::Info, summary));

    // Discord leaves most members out of this event on larger servers
    if (guild.members.len() as u64) < guild.member_count {
        let admin = data.admin.clone();
        tokio::spawn(async move {
            if let Err(e) = admin.refresh_cache().await {
                admin.log(LogLevel::Warn, format!("Couldn't load the member list: {}", e));
            }
        });
    }
    Ok(())
}
