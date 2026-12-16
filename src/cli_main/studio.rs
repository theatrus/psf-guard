//! Commands that prepare and open PSF Studio pictures.

use super::*;
use crate::cli::{
    StudioArgs, StudioFilesArgs, StudioPrepareArgs, StudioSourcesArgs, StudioToolArgs,
};

/// Runs `psf-guard studio-sources`.
pub(super) fn run_studio_sources(args: StudioSourcesArgs) -> Result<()> {
    let StudioSourcesArgs {
        server,
        db,
        token,
        project,
        target,
        channels,
        document,
        apply,
        output,
    } = args;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(crate::commands::studio_sources::studio_sources(
        crate::commands::studio_sources::StudioSourcesOptions {
            server,
            database: db,
            token: studio_token(token, std::env::var("PSF_GUARD_TOKEN").ok()),
            project_id: project,
            target_id: target,
            channels,
            document: document.map(Into::into),
            apply: apply.map(Into::into),
            output: output.into(),
        },
    ))?;
    Ok(())
}

/// Runs `psf-guard studio-files`.
pub(super) fn run_studio_files(args: StudioFilesArgs) -> Result<()> {
    let StudioFilesArgs {
        channels,
        document,
        apply,
        pointing,
        output,
    } = args;
    crate::commands::studio_sources::studio_files(
        crate::commands::studio_sources::StudioFilesOptions {
            channels,
            apply: apply.map(Into::into),
            document: document.map(Into::into),
            pointing: pointing
                .map(|text| {
                    let values = text
                        .split(',')
                        .map(|value| value.trim().parse::<f64>())
                        .collect::<Result<Vec<_>, _>>()?;
                    match values[..] {
                        [ra, dec, scale] => Ok((ra, dec, scale)),
                        _ => anyhow::bail!("--pointing takes three numbers: RA,DEC,SCALE"),
                    }
                })
                .transpose()?,
            output: output.into(),
        },
    )?;
    Ok(())
}

/// Runs `psf-guard studio`.
pub(super) fn run_studio(args: StudioArgs) -> Result<()> {
    let StudioArgs {
        server,
        db,
        token,
        project,
        target,
        channels,
        mut files,
        unnamed,
        pointing,
        folder,
        name,
        app,
        no_open,
    } = args;
    let pointing = pointing
        .map(|text| {
            let values = text
                .split(',')
                .map(|value| value.trim().parse::<f64>())
                .collect::<Result<Vec<_>, _>>()?;
            match values[..] {
                [ra, dec, scale] => Ok((ra, dec, scale)),
                _ => anyhow::bail!("--pointing takes three numbers: RA,DEC,SCALE"),
            }
        })
        .transpose()?;
    for file in unnamed {
        files.push(crate::commands::studio_sources::channel_and_file(&file)?);
    }
    let from = match (server, db, project, target) {
        (Some(server), Some(database), Some(project_id), Some(target_id)) => {
            crate::commands::studio_sources::StudioFrom::Server {
                server,
                database,
                token: studio_token(token, std::env::var("PSF_GUARD_TOKEN").ok()),
                project_id,
                target_id,
                channels,
            }
        }
        _ if !files.is_empty() => crate::commands::studio_sources::StudioFrom::Files {
            channels: files,
            pointing,
        },
        _ => anyhow::bail!(
            "say where the stacks are: --server with --db, --project and --target, or --channel"
        ),
    };
    crate::commands::studio_sources::studio(crate::commands::studio_sources::StudioOptions {
        from,
        folder: folder.into(),
        name,
        app: app.map(Into::into),
        open: !no_open,
    })?;
    Ok(())
}

/// Runs `psf-guard studio-prepare`.
pub(super) fn run_studio_prepare(args: StudioPrepareArgs) -> Result<()> {
    let StudioPrepareArgs {
        sources,
        document,
        apply,
        output,
    } = args;
    crate::commands::studio_sources::studio_prepare(
        crate::commands::studio_sources::StudioPrepareOptions {
            sources: sources.into(),
            apply: apply.map(Into::into),
            document: document.map(Into::into),
            output: output.into(),
        },
    )
}

/// Runs `psf-guard studio-tool`.
pub(super) fn run_studio_tool(args: StudioToolArgs) -> Result<()> {
    let StudioToolArgs {
        input,
        tool,
        output,
        stars,
        cache,
        shifted,
    } = args;
    crate::commands::studio_sources::studio_tool(
        crate::commands::studio_sources::StudioToolOptions {
            input: input.into(),
            tool,
            output: output.into(),
            stars: stars.map(Into::into),
            cache: cache.into(),
            shifted,
        },
    )
}

/// The API token `psf-guard studio` and `psf-guard studio-sources` send:
/// `--token` when it is given, else `PSF_GUARD_TOKEN`, which PSF Studio
/// sets because an argument is visible in `ps`. A token given on the
/// command line wins, so a variable left set for another server is not
/// sent in its place.
fn studio_token(argument: Option<String>, environment: Option<String>) -> Option<String> {
    let given = |value: Option<String>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    given(argument).or_else(|| given(environment))
}

#[cfg(test)]
mod tests {
    use super::studio_token;

    #[test]
    fn studio_takes_the_token_argument_before_the_environment() {
        let some = |value: &str| Some(value.to_string());
        assert_eq!(
            studio_token(some(" psfg_arg "), some("psfg_env")),
            some("psfg_arg")
        );
        assert_eq!(
            studio_token(some("  "), some(" psfg_env ")),
            some("psfg_env")
        );
        assert_eq!(studio_token(None, some("psfg_env")), some("psfg_env"));
        assert_eq!(studio_token(some("psfg_arg"), some("  ")), some("psfg_arg"));
        assert_eq!(studio_token(some("psfg_arg"), None), some("psfg_arg"));
        assert_eq!(studio_token(None, None), None);
    }
}
