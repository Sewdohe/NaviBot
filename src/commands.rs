use crate::types::{Context, Error};

/// Reload all plugins and re-sync slash commands.
#[poise::command(prefix_command, owners_only)]
pub async fn reload(ctx: Context<'_>) -> Result<(), Error> {
    let report = tokio::task::block_in_place(|| ctx.data().admin.reload())?;
    ctx.say(report.summary().1).await?;
    Ok(())
}

/// Upload slash commands without re-running plugins.
#[poise::command(prefix_command, owners_only)]
pub async fn sync(ctx: Context<'_>) -> Result<(), Error> {
    let commands = crate::engine::read_slash_commands(&ctx.data().lua())?;
    ctx.say("⏳ Syncing commands...").await?;
    let report = crate::engine::upload_slash_commands(ctx.http(), commands).await?;
    ctx.say(report).await?;
    Ok(())
}
