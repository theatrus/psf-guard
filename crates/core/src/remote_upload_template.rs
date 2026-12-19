//! The folder templates that place remote uploads, and their check. The
//! server and the configuration file both check a template with
//! [`validate_directory_template`].

use anyhow::Result;

pub const MAX_DIRECTORY_TEMPLATE_BYTES: usize = 512;
const MAX_DIRECTORY_TEMPLATE_COMPONENTS: usize = 16;

pub const DIRECTORY_TEMPLATE_TOKENS: &[&str] = &[
    "%TARGET%",
    "%PROJECT%",
    "%DATE%",
    "%NIGHT%",
    "%YEAR%",
    "%TYPE%",
    "%FILTER%",
    "%TELESCOPE%",
    "%CAMERA%",
    "%EXPOSURE%",
    "%GAIN%",
];

/// Validate a relative directory-only template. The uploaded basename is
/// always appended separately by the server.
pub fn validate_directory_template(template: &str) -> Result<()> {
    let template = template.trim();
    if template.is_empty() {
        anyhow::bail!("remote upload directory template cannot be empty");
    }
    if template.len() > MAX_DIRECTORY_TEMPLATE_BYTES {
        anyhow::bail!(
            "remote upload directory template cannot exceed {MAX_DIRECTORY_TEMPLATE_BYTES} bytes"
        );
    }
    if template.starts_with(['/', '\\']) || template.contains(':') {
        anyhow::bail!("remote upload directory template must be a relative path");
    }

    let components = template.split(['/', '\\']).collect::<Vec<_>>();
    if components.len() > MAX_DIRECTORY_TEMPLATE_COMPONENTS
        || components
            .iter()
            .any(|component| component.is_empty() || matches!(*component, "." | ".."))
    {
        anyhow::bail!("remote upload directory template contains an invalid path component");
    }
    if template.chars().any(char::is_control) {
        anyhow::bail!("remote upload directory template cannot contain control characters");
    }

    for component in components {
        let mut remaining = component;
        while let Some(start) = remaining.find('%') {
            let after_start = &remaining[start + 1..];
            let Some(end) = after_start.find('%') else {
                anyhow::bail!("remote upload directory template contains an incomplete token");
            };
            let token = &remaining[start..start + end + 2];
            if !DIRECTORY_TEMPLATE_TOKENS.contains(&token) {
                anyhow::bail!("unknown remote upload directory token {token}");
            }
            remaining = &remaining[start + end + 2..];
        }
    }

    if !template.contains("%TARGET%") || !template.contains("%TYPE%") {
        anyhow::bail!("remote upload directory template must include %TARGET% and %TYPE%");
    }
    Ok(())
}
