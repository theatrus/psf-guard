//! Commands that run the server, workers, backups and calibration tools.

use super::*;
use crate::cli::args::{
    BackupArgs, CalibrationCommand, FlatGroupsArgs, ServerArgs, WorkerArgs, WorkerServiceAction,
};

/// Runs `psf-guard worker`.
pub(super) fn run_worker(args: WorkerArgs) -> Result<()> {
    let WorkerArgs {
        server,
        config,
        tray,
        token,
        name,
        files,
        maps,
        work_dir,
        rc_astro,
        graxpert,
        onnxruntime,
        both_engines,
        work,
        slots,
    } = args;
    use crate::worker::{WorkerLaunch, WorkerSettings};
    let settings_path = || -> Result<std::path::PathBuf> {
        config
            .clone()
            .map(Into::into)
            .map_or_else(WorkerSettings::default_path, Ok)
    };
    if tray {
        crate::worker::run_tray(settings_path()?)?;
    } else if config.is_some() {
        crate::worker::run(WorkerLaunch::Settings(settings_path()?))?;
    } else {
        crate::worker::run(WorkerLaunch::Arguments(Box::new(
            crate::worker::WorkerArgs {
                server: server.expect("clap requires --server"),
                token,
                name,
                files,
                maps,
                work_dir,
                rc_astro,
                graxpert,
                onnxruntime,
                both_engines,
                work,
                slots,
            },
        )))?;
    }
    Ok(())
}

/// Runs `psf-guard worker-service`.
pub(super) fn run_worker_service(action: WorkerServiceAction) -> Result<()> {
    use crate::cli::args::WorkerServiceAction;
    use crate::worker::{service, WorkerSettings};
    match action {
        WorkerServiceAction::Install {
            config,
            account,
            virtual_account,
            new_password,
            password_stdin,
        } => {
            let path = match config {
                Some(config) => std::path::PathBuf::from(config),
                None => WorkerSettings::default_path()?,
            };
            let options = service::InstallOptions {
                run_as: match (virtual_account, account) {
                    (true, _) => service::RunAs::Virtual,
                    (false, Some(name)) => service::RunAs::Account(name),
                    (false, None) => service::RunAs::Installer,
                },
                password: if password_stdin {
                    service::Password::Stdin
                } else if new_password {
                    service::Password::Again
                } else {
                    service::Password::WhenChanged
                },
            };
            let installed = service::install(&path, &options)?;
            if let Some(replaced) = &installed.replaced {
                println!(
                    "Moved the service from {replaced} to {}. Its task files were \
                             deleted; the server queues those tasks again.",
                    installed.account
                );
            }
            if installed.deleted_virtual_profile {
                println!("Deleted the profile of the old service account.");
            }
            if installed.granted_service_logon {
                println!(
                    "Gave {} the right to log on as a service. Uninstalling the \
                             service removes it.",
                    installed.account
                );
            }
            println!(
                "The PSF Guard Worker service runs as {} with a copy of the settings \
                         in {}. After you change them, or update PSF Guard, run this command \
                         again.",
                installed.account,
                path.display()
            );
            match service::turn_off_desktop_worker(&path) {
                Ok(off) => {
                    if off.stopped {
                        println!("Stopped the desktop worker, which uses the same settings.");
                    }
                    if off.login {
                        println!(
                            "Turned off Start worker at login. The service starts with Windows."
                        );
                    }
                }
                Err(error) => eprintln!(
                    "The desktop worker could not be turned off: {error:#}. Click Stop worker \
                     and turn off Start worker at login in Settings › Performance › Workers › \
                     Worker on this computer."
                ),
            }
        }
        WorkerServiceAction::Uninstall => {
            service::uninstall()?;
            println!("Stopped and removed the PSF Guard Worker service");
        }
        WorkerServiceAction::Run { config } => service::run(config.into())?,
    }
    Ok(())
}

/// Runs `psf-guard server`.
pub(super) fn run_server(args: ServerArgs) -> Result<()> {
    let ServerArgs {
        config,
        registry,
        database,
        image_dirs,
        static_dir,
        cache_dir,
        stack_dir,
        calibration_dir,
        port,
        host,
        pregenerate_screen,
        pregenerate_large,
        pregenerate_original,
        pregenerate_annotated,
        pregenerate_all,
        cache_expiry,
        allow_database_management,
        director_meta,
        allow_anonymous_access,
    } = args;
    use psf_guard_core::config::Config;
    use psf_guard_core::db_registry::DbRegistry;
    use std::path::PathBuf;

    // 1) Resolve and load the database registry.
    let registry_path = match registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let mut db_registry = DbRegistry::load_or_init(&registry_path)
        .with_context(|| format!("loading registry at {}", registry_path.display()))?;

    // 2) If the user passed a positional DB, register it (idempotent).
    if let Some(db_path) = database {
        if db_registry.find_by_path(&db_path).is_none() {
            let name = PathBuf::from(&db_path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Database".to_string());
            db_registry
                .add(name, db_path.clone(), image_dirs.clone(), None)
                .with_context(|| format!("registering {}", db_path))?;
            db_registry
                .save(&registry_path)
                .with_context(|| format!("saving registry to {}", registry_path.display()))?;
            eprintln!("Registered new database in {}", registry_path.display());
        } else if !image_dirs.is_empty() {
            eprintln!(
                "Database already registered; positional image dirs ignored \
                         (edit the registry to update them)"
            );
        }
    }

    // 3) Load shared TOML config for port/cache_dir/pregeneration knobs.
    let server_config_path = config
        .as_ref()
        .map(|path| std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path)));
    let mut app_config = if let Some(config_path) = config {
        Config::from_file(&config_path)
            .with_context(|| format!("Failed to load config file: {}", config_path))?
    } else {
        Config::default()
    };
    app_config.merge_with_cli(None, None, port, host, cache_dir);
    app_config.merge_storage_cli(stack_dir, calibration_dir);

    // We deliberately do NOT call app_config.validate() — the DB path
    // requirement no longer applies (DBs come from the registry).

    use psf_guard_catalog::image_previews::PregenerationConfig;
    let pregeneration_config = if pregenerate_all
        || pregenerate_screen
        || pregenerate_large
        || pregenerate_original
        || pregenerate_annotated
    {
        PregenerationConfig::from_server_args(
            pregenerate_screen,
            pregenerate_large,
            pregenerate_original,
            pregenerate_annotated,
            pregenerate_all,
            &cache_expiry,
        )?
    } else {
        PregenerationConfig::from_config(app_config.get_pregeneration())
    };

    let server_host = app_config.get_host();
    let server_port = app_config.get_port();
    let worker_policy = app_config.get_worker_policy();
    let preview_encoding = app_config.server.preview_encoding()?;
    let preview_color_default = app_config.server.preview_color();
    let site_banner = app_config.get_site_banner()?;
    let forecasts = app_config.get_forecasts()?;
    let auth_registry_path =
        psf_guard_core::auth_registry::AuthRegistry::path_for_database_registry(&registry_path);
    let auth_registry = psf_guard_core::auth_registry::AuthRegistry::load(&auth_registry_path)
        .with_context(|| {
            format!(
                "loading browser users from {}",
                auth_registry_path.display()
            )
        })?;
    let server_auth = psf_guard_auth::ServerAuth::from_sources(
        app_config.server.auth.as_ref(),
        &auth_registry,
        server_port,
    )?;
    // Open the configured databases for remote sync and image upload.
    // This edits the in-memory list only — the registry on disk keeps
    // whatever the desktop Settings panel put there.
    let mut databases = db_registry.databases.clone();
    let remote_access = psf_guard_core::config::apply_remote_access(
        &mut databases,
        &app_config.remote_sync,
        &app_config.remote_upload,
    )?;
    if !remote_access.is_empty() {
        eprintln!("Remote access enabled for: {}", remote_access.join(", "));
    }
    let astrometry_config = db_registry.astrometry.clone();

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        psf_guard_server::run_server_with_config(psf_guard_server::ServerConfig {
            databases,
            static_dir,
            storage: app_config.storage_config(),
            host: server_host,
            port: server_port,
            pregeneration_config,
            registry_path: Some(registry_path),
            allow_database_management,
            director_meta,
            allow_anonymous_access,
            site_banner,
            auth: server_auth,
            worker_policy,
            preview_encoding,
            preview_color_default,
            keep_failed_uploads: app_config.server.keep_failed_uploads(),
            forecasts,
            astrometry_config,
            shutdown: None,
            config_path: server_config_path,
        })
        .await
    })?;
    Ok(())
}

/// Runs `psf-guard backup`.
pub(super) fn run_backup(args: BackupArgs) -> Result<()> {
    let BackupArgs {
        destination,
        scope,
        include_secrets,
        dry_run,
        registry,
        config,
        director_meta,
    } = args;
    psf_guard_backup::command::run(psf_guard_backup::command::BackupArgs {
        destination: destination.into(),
        scope,
        include_secrets,
        dry_run,
        registry: registry.map(Into::into),
        config: config.map(Into::into),
        director_meta: director_meta.map(Into::into),
    })
}

/// Runs `psf-guard calibration`.
pub(super) fn run_calibration(action: CalibrationCommand) -> Result<()> {
    match action {
        CalibrationCommand::RepairDuplicates {
            db,
            dry_run,
            map_prefix,
        } => psf_guard_core::commands::calibration_repair::repair_duplicates(
            Path::new(&db),
            dry_run,
            map_prefix.as_deref(),
        ),
    }
}

/// Runs `psf-guard flat-groups`.
pub(super) fn run_flat_groups(args: FlatGroupsArgs) -> Result<()> {
    let FlatGroupsArgs {
        catalog,
        work,
        images,
        map_prefix,
        report,
        lights,
        fresh,
    } = args;
    psf_guard_core::commands::flat_groups::run(
        Path::new(&catalog),
        Path::new(&work),
        &images,
        &map_prefix,
        report.as_deref().map(Path::new),
        lights,
        fresh,
    )
}
