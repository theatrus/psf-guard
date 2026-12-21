use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use std::path::PathBuf;

use crate::{
    auth_registry::{AuthRegistry, AuthTokenRecord, AuthUserRecord},
    db_registry::DbRegistry,
};

pub fn manage_users(action: UserCommand) -> Result<()> {
    let registry_argument = match &action {
        UserCommand::List { registry }
        | UserCommand::Add { registry, .. }
        | UserCommand::Remove { registry, .. } => registry,
        UserCommand::Token { action } => match action {
            TokenCommand::List { registry, .. }
            | TokenCommand::Create { registry, .. }
            | TokenCommand::Revoke { registry, .. } => registry,
        },
    };
    let database_registry_path = match registry_argument {
        Some(path) => PathBuf::from(path),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let auth_path = AuthRegistry::path_for_database_registry(&database_registry_path);
    let mut registry = AuthRegistry::load(&auth_path)?;

    match action {
        UserCommand::List { .. } => {
            if registry.users.is_empty() {
                println!("No browser users in {}", auth_path.display());
            } else {
                println!("{:<32} {:<12} EMAIL", "USERNAME", "ROLE");
                for user in &registry.users {
                    println!(
                        "{:<32} {:<12} {}",
                        user.username,
                        user.role,
                        user.email.as_deref().unwrap_or("")
                    );
                }
                println!("\nAuth registry: {}", auth_path.display());
            }
        }
        UserCommand::Add {
            username,
            role,
            email,
            password_file,
            replace,
            ..
        } => {
            let password = read_new_password(password_file.as_deref())?;
            let previous_email = if replace && email.is_none() {
                registry
                    .users
                    .iter()
                    .find(|user| user.username == username)
                    .and_then(|user| user.email.clone())
            } else {
                None
            };
            let user = AuthUserRecord::new_with_email(
                &username,
                role.into(),
                email.as_deref().or(previous_email.as_deref()),
                &password,
            )?;
            registry.add(user, replace)?;
            registry.save(&auth_path)?;
            println!(
                "{} user '{}' in {}",
                if replace { "Saved" } else { "Added" },
                username,
                auth_path.display()
            );
            println!("Restart the server to apply this change.");
        }
        UserCommand::Remove {
            username,
            allow_empty,
            ..
        } => {
            if registry.users.len() == 1 && registry.users[0].username == username && !allow_empty {
                anyhow::bail!("'{username}' is the last user; pass --allow-empty to remove it");
            }
            registry.remove(&username)?;
            registry.save(&auth_path)?;
            println!("Removed user '{}' from {}", username, auth_path.display());
            // Their saved view preferences go too, so a later account of
            // the same name starts clean. The account is already gone, so a
            // preferences file that cannot be read or written is only
            // reported: the server drops the entry when it next starts.
            // The file is locked against a running server's own writes.
            if let Err(error) =
                crate::user_preferences::forget_user(&database_registry_path, &username)
            {
                eprintln!(
                    "Warning: could not drop '{username}''s saved view preferences: {error:#}. \
                     The server drops them when it next starts."
                );
            }
            println!("Restart the server to apply this change.");
        }
        UserCommand::Token { action } => manage_tokens(action, &mut registry, &auth_path)?,
    }
    Ok(())
}

fn manage_tokens(
    action: TokenCommand,
    registry: &mut AuthRegistry,
    auth_path: &std::path::Path,
) -> Result<()> {
    match action {
        TokenCommand::List { user, .. } => {
            let tokens = registry
                .tokens
                .iter()
                .filter(|token| user.as_deref().is_none_or(|user| token.username == user))
                .collect::<Vec<_>>();
            if tokens.is_empty() {
                println!("No API tokens in {}", auth_path.display());
                return Ok(());
            }
            println!(
                "{:<18} {:<24} {:<11} {:<20} {:<20} LABEL",
                "ID", "USERNAME", "ACCESS", "CREATED", "EXPIRES"
            );
            for token in tokens {
                println!(
                    "{:<18} {:<24} {:<11} {:<20} {:<20} {}",
                    token.id,
                    token.username,
                    if token.read_only {
                        "read-only"
                    } else {
                        "user role"
                    },
                    format_unix(token.created_at),
                    token
                        .expires_at
                        .map(format_unix)
                        .unwrap_or_else(|| "never".to_string()),
                    token.label
                );
            }
            println!("\nAuth registry: {}", auth_path.display());
        }
        TokenCommand::Create {
            username,
            label,
            read_only,
            expires_days,
            ..
        } => {
            if !registry.users.iter().any(|user| user.username == username) {
                anyhow::bail!("user '{username}' does not exist");
            }
            let (secret, record) =
                AuthTokenRecord::mint(&username, &label, read_only, expires_days)?;
            let id = record.id.clone();
            registry.add_token(record)?;
            registry.save(auth_path)?;
            println!("Created token {id} for '{username}'. Copy it now; it is not shown again:");
            println!();
            println!("{secret}");
            println!();
            println!("Send it as `Authorization: Bearer {secret}`.");
            println!("Restart the server to apply this change.");
        }
        TokenCommand::Revoke { id, .. } => {
            let removed = registry.revoke_token(&id, None)?;
            registry.save(auth_path)?;
            println!(
                "Revoked token {} ('{}') of '{}'",
                removed.id, removed.label, removed.username
            );
            println!("Restart the server to apply this change.");
        }
    }
    Ok(())
}

fn format_unix(seconds: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0)
        .map(|time| time.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| seconds.to_string())
}

fn read_new_password(password_file: Option<&str>) -> Result<String> {
    if let Some(path) = password_file {
        return Ok(std::fs::read_to_string(path)
            .with_context(|| format!("reading password from {path}"))?
            .trim_end_matches(['\r', '\n'])
            .to_string());
    }
    let password = rpassword::prompt_password("Password: ").context("reading password")?;
    let confirmation = rpassword::prompt_password("Confirm password: ")
        .context("reading password confirmation")?;
    if password != confirmation {
        anyhow::bail!("passwords do not match");
    }
    Ok(password)
}

#[derive(Subcommand)]
pub enum UserCommand {
    /// List configured browser users.
    List {
        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Add a browser user.
    Add {
        /// Login name.
        username: String,

        /// Access granted to the user.
        #[arg(long, value_enum)]
        role: UserRoleArg,

        /// Optional contact email.
        #[arg(long)]
        email: Option<String>,

        /// Read the password from this file. If omitted, prompt twice.
        #[arg(long)]
        password_file: Option<String>,

        /// Replace an existing user with the same name.
        #[arg(long)]
        replace: bool,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Manage personal API tokens for scripts and MCP clients.
    Token {
        #[command(subcommand)]
        action: TokenCommand,
    },

    /// Remove a browser user.
    Remove {
        /// Login name.
        username: String,

        /// Permit removal of the last user. This disables browser
        /// authentication after restart.
        #[arg(long)]
        allow_empty: bool,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum TokenCommand {
    /// List tokens. The secret is never shown again.
    List {
        /// Show one user's tokens.
        #[arg(long)]
        user: Option<String>,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Mint a token for a user and print it once.
    Create {
        /// The user the token acts as.
        username: String,

        /// What the token is for, such as "claude on laptop".
        #[arg(long)]
        label: String,

        /// Grant read access only, whatever the user's role.
        #[arg(long)]
        read_only: bool,

        /// Expire after this many days. Omit for no expiry.
        #[arg(long)]
        expires_days: Option<u32>,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Revoke a token by id.
    Revoke {
        /// The token id from `users token list`.
        id: String,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum UserRoleArg {
    ReadOnly,
    ReadWrite,
}

impl From<UserRoleArg> for crate::auth_registry::AccessRole {
    fn from(value: UserRoleArg) -> Self {
        match value {
            UserRoleArg::ReadOnly => Self::ReadOnly,
            UserRoleArg::ReadWrite => Self::ReadWrite,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_files_keep_spaces_but_drop_the_final_newline() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("password");
        std::fs::write(&path, "  a password with spaces  \r\n").unwrap();

        assert_eq!(
            read_new_password(path.to_str()).unwrap(),
            "  a password with spaces  "
        );
    }
}
