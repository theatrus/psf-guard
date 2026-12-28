use super::*;
use chrono::TimeZone;
use psf_guard_core::db_registry::{DbRegistry, PeerEntry};
use psf_stacking::ids::{ProjectId, TargetId};
use rusqlite::Connection;
use std::io::Read;

struct Setup {
    _dir: tempfile::TempDir,
    root: PathBuf,
    locations: Locations,
    registry: DbRegistry,
}

fn catalog(path: &Path, frames: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut connection = Connection::open(path).unwrap();
    connection
        .execute_batch(
            "PRAGMA user_version = 21;
             CREATE TABLE project (Id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, projectId INTEGER);
             CREATE TABLE psf_guard_calibration_schema (singleton INTEGER PRIMARY KEY, version INTEGER);
             INSERT INTO psf_guard_calibration_schema VALUES (1, 9);",
        )
        .unwrap();
    // One transaction, not a disk flush per row.
    let rows = connection.transaction().unwrap();
    for _ in 0..frames {
        rows.execute("INSERT INTO acquiredimage (projectId) VALUES (1)", [])
            .unwrap();
    }
    rows.commit().unwrap();
}

/// A registry with two catalogs (one gone), a peer key, accounts, a
/// collaboration credentials file, a Director store and a server config.
fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let registry_path = config.join("config.json");
    let mut registry = DbRegistry::default();
    let rig = root.join("rig").join("schedulerdb.sqlite");
    catalog(&rig, 12);
    registry
        .add(
            "Imaging Rig".into(),
            rig.display().to_string(),
            vec![root.join("images").display().to_string()],
            Some("imaging-rig".into()),
        )
        .unwrap();
    registry
        .add(
            "Gone".into(),
            root.join("gone")
                .join("missing.sqlite")
                .display()
                .to_string(),
            vec![],
            Some("gone".into()),
        )
        .unwrap();
    registry.peers.push(PeerEntry {
        id: "scope".into(),
        name: "Scope".into(),
        base_url: "https://scope.example".into(),
        token: "psfg-peer-secret-0123456789".into(),
        catalog_id: None,
    });
    registry.save(&registry_path).unwrap();
    std::fs::write(
        config.join("auth.json"),
        r#"{"schema_version":1,"users":[]}"#,
    )
    .unwrap();
    std::fs::write(config.join("user-preferences.json"), "{}").unwrap();
    std::fs::write(
        config.join("collaboration-credentials.json"),
        r#"{"version":1,"entries":[]}"#,
    )
    .unwrap();
    let director = Connection::open(config.join("director-meta.sqlite")).unwrap();
    director
        .execute_batch("CREATE TABLE plan (id INTEGER PRIMARY KEY); INSERT INTO plan VALUES (1);")
        .unwrap();
    drop(director);
    let toml = root.join("psf-guard.toml");
    std::fs::write(
        &toml,
        "[server]\nport = 3000\n\n[[remote_sync]]\ndatabase = \"imaging-rig\"\ntoken = \"a-remote-sync-token-long-enough\"\n",
    )
    .unwrap();
    let cache = root.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(
        cache.join("remote-sync-audit.jsonl"),
        "{\"action\":\"apply\"}\n",
    )
    .unwrap();
    Setup {
        locations: Locations {
            registry: registry_path,
            server_config: Some(toml),
            director_meta: None,
            cache_root: Some(cache),
        },
        registry,
        root,
        _dir: dir,
    }
}

fn entries(path: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (entry.name().unwrap().to_string(), bytes)
        })
        .collect()
}

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn moment(seconds: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_790_000_000 + seconds, 0).unwrap()
}

#[test]
fn a_full_backup_holds_the_settings_and_every_reachable_catalog() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let destination = setup.root.join("backups");
    let written = write(
        &plan,
        &destination,
        Trigger::Manual,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    assert!(written.file_name.starts_with("psf-guard-backup-"));
    assert!(written.file_name.ends_with("-full.zip"));
    assert!(is_archive_name(&written.file_name));

    let files = entries(&written.path);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        vec![
            "README.txt",
            "catalogs/imaging-rig/schedulerdb.sqlite",
            "manifest.json",
            "meta/auth.json",
            "meta/config.json",
            "meta/director-meta.sqlite",
            "meta/psf-guard.toml",
            "meta/remote-sync-audit.jsonl",
            "meta/user-preferences.json",
        ]
    );

    let manifest: Manifest = serde_json::from_slice(&files["manifest.json"]).unwrap();
    assert_eq!(manifest, written.manifest);
    assert_eq!(manifest.format, FORMAT);
    assert_eq!(manifest.psf_guard_version, psf_guard_core::VERSION);
    assert_eq!(manifest.scope, BackupScope::Full);
    assert_eq!(manifest.trigger, Trigger::Manual);
    assert_eq!(manifest.secrets, SecretsMode::Redacted);
    // Every file's checksum and size match what the archive holds, and
    // its source says where it goes back.
    for file in &manifest.files {
        let bytes = &files[&file.path];
        assert_eq!(file.sha256, sha(bytes), "{}", file.path);
        assert_eq!(file.bytes, bytes.len() as u64, "{}", file.path);
        assert!(Path::new(&file.source).is_absolute());
    }
    let catalog = manifest
        .files
        .iter()
        .find(|file| file.role == FileRole::Catalog)
        .unwrap();
    assert_eq!(catalog.catalog_id.as_deref(), Some("imaging-rig"));
    let info = catalog.sqlite.as_ref().unwrap();
    assert_eq!(info.user_version, 21);
    assert_eq!(info.psf_guard_schema, Some(9));
    assert_eq!(info.acquired_images, Some(12));
    assert_eq!(info.quick_check, "ok");
    // The unreachable catalog is recorded, not silently dropped.
    let gone = manifest.catalogs.iter().find(|c| c.id == "gone").unwrap();
    assert!(!gone.included);
    assert!(gone.problem.as_deref().unwrap().contains("not reachable"));
    assert!(manifest
        .catalogs
        .iter()
        .any(|c| c.id == "imaging-rig" && c.included));
    // The archive's catalog opens as a database.
    let restored = setup.root.join("restored.sqlite");
    std::fs::write(&restored, &files["catalogs/imaging-rig/schedulerdb.sqlite"]).unwrap();
    let count: i64 = Connection::open(&restored)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 12);
    // Nothing of the work in progress is left behind.
    let leftovers: Vec<String> = std::fs::read_dir(&destination)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, vec![written.file_name.clone()]);
}

#[test]
fn secrets_are_left_out_unless_asked_for() {
    let setup = setup();
    let destination = setup.root.join("backups");
    let redacted = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
    assert_eq!(redacted.omitted.len(), 1);
    assert_eq!(redacted.omitted[0].role, FileRole::CollaborationCredentials);
    let written = write(
        &redacted,
        &destination,
        Trigger::Cli,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    let files = entries(&written.path);
    let registry = String::from_utf8(files["meta/config.json"].clone()).unwrap();
    assert!(!registry.contains("psfg-peer-secret"));
    let toml = String::from_utf8(files["meta/psf-guard.toml"].clone()).unwrap();
    assert!(!toml.contains("a-remote-sync-token-long-enough"));
    assert!(!files.contains_key("meta/collaboration-credentials.json"));
    let config = written
        .manifest
        .files
        .iter()
        .find(|file| file.role == FileRole::Registry)
        .unwrap();
    assert_eq!(config.redacted, vec!["1 peer key"]);
    // Meta only: catalogs are listed but not copied.
    assert!(!files.keys().any(|name| name.starts_with("catalogs/")));
    assert!(written.manifest.catalogs.iter().all(|c| !c.included));

    let kept = plan(&setup.locations, &setup.registry, BackupScope::Meta, true);
    assert!(kept.omitted.is_empty());
    let written = write(
        &kept,
        &destination,
        Trigger::Cli,
        moment(1),
        &Hooks::quiet(),
    )
    .unwrap();
    let files = entries(&written.path);
    assert!(String::from_utf8(files["meta/config.json"].clone())
        .unwrap()
        .contains("psfg-peer-secret"));
    assert!(files.contains_key("meta/collaboration-credentials.json"));
    assert_eq!(written.manifest.secrets, SecretsMode::Included);
}

#[test]
fn a_stopped_backup_leaves_nothing_in_the_folder() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let destination = setup.root.join("backups");
    let calls = std::cell::Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() > 4
    };
    let hooks = Hooks {
        cancelled: &cancelled,
        ..Hooks::quiet()
    };
    let error = write(&plan, &destination, Trigger::Manual, moment(0), &hooks).unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error:#}");
    assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
}

#[test]
fn a_backup_never_replaces_a_file_already_there() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
    let destination = setup.root.join("backups");
    std::fs::create_dir_all(&destination).unwrap();
    let name = archive_name(moment(0), BackupScope::Meta, Trigger::Manual);
    std::fs::write(destination.join(&name), "someone else's").unwrap();
    let written = write(
        &plan,
        &destination,
        Trigger::Manual,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    assert_ne!(written.file_name, name);
    assert!(is_archive_name(&written.file_name));
    assert_eq!(
        std::fs::read_to_string(destination.join(&name)).unwrap(),
        "someone else's"
    );
}

#[test]
fn progress_reaches_the_whole_and_files_are_counted() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let seen = std::cell::RefCell::new(Vec::new());
    let progress = |p: &Progress| seen.borrow_mut().push(p.clone());
    let hooks = Hooks {
        progress: &progress,
        ..Hooks::quiet()
    };
    write(
        &plan,
        &setup.root.join("b"),
        Trigger::Manual,
        moment(0),
        &hooks,
    )
    .unwrap();
    let seen = seen.into_inner();
    let last = seen.last().unwrap();
    assert_eq!(last.stage, "finishing");
    assert_eq!(last.files_done, plan.items.len());
    assert_eq!(last.bytes_done, last.bytes_total);
    assert!(seen
        .windows(2)
        .all(|pair| pair[0].bytes_done <= pair[1].bytes_done));
    assert!(seen
        .iter()
        .any(|p| p.current.as_deref() == Some("catalog imaging-rig")));
}

#[test]
fn pruning_touches_only_the_schedules_own_archives() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
    let destination = setup.root.join("backups");
    std::fs::create_dir(&destination).unwrap();
    let mut scheduled = Vec::new();
    for day in 0..4 {
        let written = write(
            &plan,
            &destination,
            Trigger::Schedule,
            moment(day * 86_400),
            &Hooks::quiet(),
        )
        .unwrap();
        scheduled.push(written.file_name);
    }
    let manual = write(
        &plan,
        &destination,
        Trigger::Manual,
        moment(-86_400),
        &Hooks::quiet(),
    )
    .unwrap()
    .file_name;
    // Named like ours, but no manifest: not ours.
    let impostor = archive_name(moment(-5 * 86_400), BackupScope::Meta, Trigger::Schedule);
    std::fs::write(destination.join(&impostor), "not a zip").unwrap();
    std::fs::write(destination.join("holiday-photos.zip"), "zip").unwrap();
    // Work in progress: an old one from a dead run, and a fresh one.
    let stale = destination.join(format!("{TEMP_PREFIX}dead.zip.partial"));
    std::fs::write(&stale, "partial").unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::set_times(&stale, std::fs::FileTimes::new().set_modified(old)).unwrap();
    let fresh = destination.join(format!("{TEMP_PREFIX}running.zip.partial"));
    std::fs::write(&fresh, "partial").unwrap();

    let listed = list(&destination);
    assert_eq!(listed.len(), 5, "the impostor is not listed");
    assert_eq!(listed[0].file_name, scheduled[3], "newest first");

    let removed = prune(
        &destination,
        psf_guard_core::backup_settings::Retention::Count { count: 2 },
        Some(&destination.join(&scheduled[3])),
        moment(4 * 86_400).timestamp(),
    )
    .unwrap()
    .removed;
    assert_eq!(removed, vec![scheduled[1].clone(), scheduled[0].clone()]);
    for kept in [&scheduled[2], &scheduled[3], &manual, &impostor] {
        assert!(destination.join(kept).exists(), "{kept} was removed");
    }
    assert!(destination.join("holiday-photos.zip").exists());
    assert!(!stale.exists(), "a dead run's partial file is cleared");
    assert!(fresh.exists(), "a running backup's file is left alone");

    // By age: everything older than a day goes, but the newest stays even
    // when it is old too.
    let removed = prune(
        &destination,
        psf_guard_core::backup_settings::Retention::Age { days: 1 },
        Some(&destination.join(&scheduled[3])),
        moment(30 * 86_400).timestamp(),
    )
    .unwrap()
    .removed;
    assert_eq!(removed, vec![scheduled[2].clone()]);
    assert!(destination.join(&scheduled[3]).exists());
    assert!(destination.join(&manual).exists());
}

#[test]
fn the_archive_just_written_survives_a_prune() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
    let destination = setup.root.join("backups");
    std::fs::create_dir(&destination).unwrap();
    let older = write(
        &plan,
        &destination,
        Trigger::Schedule,
        moment(10),
        &Hooks::quiet(),
    )
    .unwrap();
    // A clock that went back: the new archive looks older than the last.
    let newer = write(
        &plan,
        &destination,
        Trigger::Schedule,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    prune(
        &destination,
        psf_guard_core::backup_settings::Retention::Count { count: 1 },
        Some(&newer.path),
        moment(20).timestamp(),
    )
    .unwrap();
    assert!(newer.path.exists());
    assert!(older.path.exists());
}

#[test]
fn a_folder_beside_a_catalog_or_in_its_images_is_flagged() {
    let setup = setup();
    let none = destination_warnings(&setup.root.join("elsewhere"), &setup.registry, &[]);
    assert!(none.is_empty(), "{none:?}");
    let beside = destination_warnings(&setup.root.join("rig/backups"), &setup.registry, &[]);
    assert_eq!(beside.len(), 1);
    assert!(beside[0].contains("Imaging Rig"));
    let images = destination_warnings(&setup.root.join("images/b"), &setup.registry, &[]);
    assert!(images[0].contains("image folder"));
    let cache = setup.root.join("cache");
    let generated = destination_warnings(
        &cache.join("x"),
        &setup.registry,
        std::slice::from_ref(&cache),
    );
    assert!(generated[0].contains("generated files"));
}

#[test]
fn archive_names_carry_the_time_scope_and_trigger() {
    let created = Utc.with_ymd_and_hms(2026, 10, 16, 13, 0, 5).unwrap();
    assert_eq!(
        archive_name(created, BackupScope::Full, Trigger::Schedule),
        "psf-guard-backup-2026-10-16T130005Z-full-auto.zip"
    );
    assert_eq!(
        archive_name(created, BackupScope::Meta, Trigger::Manual),
        "psf-guard-backup-2026-10-16T130005Z-meta.zip"
    );
    assert!(is_archive_name(
        "psf-guard-backup-2026-10-16T130005Z-meta-2.zip"
    ));
    assert!(!is_archive_name(
        "psf-guard-backup-2026-10-16T130005Z-meta.zip.partial"
    ));
    assert!(!is_archive_name(
        "../psf-guard-backup-2026-10-16T130005Z-meta.zip"
    ));
}

#[test]
fn a_custom_registry_name_finds_its_own_siblings() {
    let locations = Locations::beside_registry("/x/registry.json");
    let files: Vec<PathBuf> = locations
        .meta_files()
        .into_iter()
        .map(|(_, _, path)| path)
        .collect();
    assert!(files.contains(&PathBuf::from("/x/registry.auth.json")));
    assert!(files.contains(&PathBuf::from("/x/registry.director-meta.sqlite")));
}

/// A schedule pointed at a removable disk or NAS mount must not write onto
/// the system disk while it is unmounted by creating every missing folder
/// up to the mount point.
#[test]
fn a_folder_on_a_missing_mount_is_not_created() {
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
    let mount = setup.root.join("Volumes").join("BackupDisk");
    let result = write(
        &plan,
        &mount.join("psf-guard"),
        Trigger::Schedule,
        moment(0),
        &Hooks::quiet(),
    );
    let error = format!("{:#}", result.as_ref().unwrap_err());
    assert!(error.contains("is its disk mounted?"), "{error}");
    assert!(
        !mount.exists(),
        "created the mount point and wrote {:?}",
        result.map(|written| written.path)
    );
    // A scheduled run needs its folder to be there; a person's run creates
    // the last folder, but not its parents.
    let missing = setup.root.join("present").join("backups");
    std::fs::create_dir(setup.root.join("present")).unwrap();
    assert!(write(
        &plan,
        &missing,
        Trigger::Schedule,
        moment(0),
        &Hooks::quiet()
    )
    .is_err());
    write(&plan, &missing, Trigger::Manual, moment(0), &Hooks::quiet()).unwrap();
    assert!(write(
        &plan,
        &setup.root.join("absent").join("backups"),
        Trigger::Manual,
        moment(0),
        &Hooks::quiet()
    )
    .is_err());
}

/// The suggested `~/Documents/psf-guard/backups` is on the home disk, so
/// any run makes it whole; another missing folder keeps the rule above.
#[test]
fn the_suggested_folder_is_made_whole() {
    let setup = setup();
    let suggested = setup
        .root
        .join("Documents")
        .join("psf-guard")
        .join("backups");
    prepare_destination_with(&suggested, Trigger::Schedule, Some(&suggested)).unwrap();
    assert!(suggested.is_dir());
    let other = setup.root.join("Elsewhere").join("backups");
    assert!(prepare_destination_with(&other, Trigger::Manual, Some(&suggested)).is_err());
    assert!(!other.exists());
    assert!(default_destination().is_some_and(|folder| folder.ends_with("psf-guard/backups")));
}

/// Two installs (the desktop app and a server, or two registries)
/// scheduled into one NAS folder must not prune each other's backups: the
/// manifest says which install made each.
#[test]
fn two_installs_sharing_a_folder_keep_their_own_archives() {
    let desktop = setup();
    let server = setup();
    let shared = desktop.root.join("nas");
    std::fs::create_dir(&shared).unwrap();
    let desktop_plan = plan(
        &desktop.locations,
        &desktop.registry,
        BackupScope::Meta,
        false,
    );
    let server_plan = plan(
        &server.locations,
        &server.registry,
        BackupScope::Meta,
        false,
    );
    let mine = write(
        &desktop_plan,
        &shared,
        Trigger::Schedule,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    let theirs = write(
        &server_plan,
        &shared,
        Trigger::Schedule,
        moment(60),
        &Hooks::quiet(),
    )
    .unwrap();
    prune(
        &shared,
        psf_guard_core::backup_settings::Retention::Count { count: 1 },
        Some(&theirs.path),
        moment(120).timestamp(),
    )
    .unwrap();
    assert!(
        mine.path.exists(),
        "the server pruned the desktop app's only backup"
    );
}

/// By hand: run with PSF_GUARD_REVIEW_DIR set to a folder on exFAT, FAT or
/// SMB to check an archive is saved there.
#[cfg(unix)]
#[test]
#[ignore]
fn writes_into_the_folder_named_by_env() {
    let Ok(folder) = std::env::var("PSF_GUARD_REVIEW_DIR") else {
        return;
    };
    let setup = setup();
    let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let written = write(
        &plan,
        Path::new(&folder),
        Trigger::Schedule,
        Utc::now(),
        &Hooks::quiet(),
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    assert!(written.path.exists());
    assert_eq!(
        read_manifest(&written.path).unwrap().trigger,
        Trigger::Schedule
    );
    use std::os::unix::fs::PermissionsExt;
    eprintln!(
        "wrote {} mode {:o}",
        written.path.display(),
        std::fs::metadata(&written.path)
            .unwrap()
            .permissions()
            .mode()
    );
}

/// Where a file system cannot rename without replacing (exFAT answers
/// ENOTSUP), the archive claims its name with an exclusive create and
/// renames over that placeholder, still never over someone else's file.
#[test]
fn the_fallback_save_claims_the_name_and_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("archive.zip");
    let mut file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    std::io::Write::write_all(&mut file, b"archive").unwrap();
    persist_over_claim(file, &target).unwrap_or_else(|(_, error)| panic!("{error}"));
    assert_eq!(std::fs::read(&target).unwrap(), b"archive");

    let theirs = dir.path().join("theirs.zip");
    std::fs::write(&theirs, "someone else's").unwrap();
    let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let (back, error) = persist_over_claim(file, &theirs).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(
        back.path().exists(),
        "the archive is handed back to try another name"
    );
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "someone else's");
}

#[cfg(unix)]
#[test]
fn an_unsupported_no_replace_rename_is_recognised() {
    assert!(no_replace_unsupported(&std::io::Error::from_raw_os_error(
        libc::ENOTSUP
    )));
    assert!(no_replace_unsupported(&std::io::Error::from_raw_os_error(
        libc::EINVAL
    )));
    assert!(!no_replace_unsupported(&std::io::Error::from_raw_os_error(
        libc::EEXIST
    )));
    assert!(!no_replace_unsupported(&std::io::Error::from_raw_os_error(
        libc::EACCES
    )));
}

/// A scheduled run that could not reach a catalog keeps the older archive
/// that holds it, whatever the retention says, and says what it missed.
#[test]
fn an_archive_holding_a_catalog_the_new_one_lacks_is_kept() {
    let setup = setup();
    let destination = setup.root.join("scheduled");
    std::fs::create_dir(&destination).unwrap();
    let full = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let complete = write(
        &full,
        &destination,
        Trigger::Schedule,
        moment(0),
        &Hooks::quiet(),
    )
    .unwrap();
    std::fs::rename(
        setup.root.join("rig").join("schedulerdb.sqlite"),
        setup.root.join("rig").join("away.sqlite"),
    )
    .unwrap();
    let partial_plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
    let partial = write(
        &partial_plan,
        &destination,
        Trigger::Schedule,
        moment(86_400),
        &Hooks::quiet(),
    )
    .unwrap();
    assert!(partial
        .manifest
        .problems
        .iter()
        .any(|problem| problem.contains("catalog imaging-rig")));
    let pruned = prune(
        &destination,
        psf_guard_core::backup_settings::Retention::Count { count: 1 },
        Some(&partial.path),
        moment(86_400).timestamp(),
    )
    .unwrap();
    assert!(pruned.removed.is_empty(), "{pruned:?}");
    assert_eq!(pruned.kept, vec![complete.file_name.clone()]);
    assert_eq!(
        pruned.kept_for.into_iter().collect::<Vec<_>>(),
        vec!["imaging-rig".to_string()]
    );
    assert!(complete.path.exists());
    assert!(!partial.settings_incomplete, "only a catalog was missed");

    // The catalog stays away: later partial runs still prune each other,
    // and only the complete archive is kept for it.
    let later = write(
        &partial_plan,
        &destination,
        Trigger::Schedule,
        moment(2 * 86_400),
        &Hooks::quiet(),
    )
    .unwrap();
    let pruned = prune(
        &destination,
        psf_guard_core::backup_settings::Retention::Count { count: 1 },
        Some(&later.path),
        moment(2 * 86_400).timestamp(),
    )
    .unwrap();
    assert_eq!(pruned.removed, vec![partial.file_name.clone()]);
    assert_eq!(pruned.kept, vec![complete.file_name.clone()]);
    assert!(complete.path.exists());
    assert!(later.path.exists());
}

mod studio_data {
    use super::*;
    use psf_guard_studio_pictures::studio_documents::{
        FileUse, NewDocument, NewExport, Save, Saved, StudioDocuments, HISTORY_ROLE,
    };

    fn document(name: &str) -> serde_json::Value {
        serde_json::from_str(&psf_studio_core::studio::Document::new(name).to_json()).unwrap()
    }

    fn put(store: &StudioDocuments, bytes: &[u8]) -> String {
        let sha = sha(bytes);
        let incoming = store.incoming_file().unwrap();
        std::fs::write(&incoming, bytes).unwrap();
        store.keep_file(&incoming, &sha).unwrap();
        sha
    }

    fn uses(role: &str, sha: &str, name: &str) -> FileUse {
        FileUse {
            role: role.to_string(),
            sha256: sha.to_string(),
            name: Some(name.to_string()),
        }
    }

    fn save(store: &StudioDocuments, id: &str, base: u32, name: &str, files: Vec<FileUse>) {
        let saved = store
            .save(
                id,
                Save {
                    base_revision: base,
                    document: document(name),
                    files,
                    preview: None,
                    name: None,
                    stacks: None,
                    saved_from: None,
                },
                "ana",
                200,
            )
            .unwrap();
        assert!(matches!(saved, Some(Saved::Saved(_))));
    }

    struct Pictures {
        store: StudioDocuments,
        iris: String,
        veil: String,
        history: String,
        later_history: String,
        layer: String,
        export: String,
        preview: String,
    }

    /// The imaging rig's Studio folder with two pictures. Iris has two
    /// revisions, each with a history file, a file a layer shows, a preview
    /// and an export. Veil has one revision and no files.
    fn pictures(setup: &Setup) -> Pictures {
        pictures_of(setup, "imaging-rig")
    }

    fn pictures_of(setup: &Setup, catalog: &str) -> Pictures {
        let folder = psf_guard_studio_pictures::studio_home::default_folder(
            &setup.locations.registry,
            &catalog.into(),
        )
        .unwrap();
        let store = StudioDocuments::at(folder);
        let history = put(&store, b"history: one step");
        let later_history = put(&store, b"history: two steps");
        let layer = put(&store, &[7u8; 4096]);
        let export = put(&store, &[9u8; 8192]);
        let preview = put(&store, b"a small image");
        let create = |name: &str, files: Vec<FileUse>, preview: Option<String>| {
            let Saved::Saved(record) = store
                .create(
                    NewDocument {
                        id: None,
                        name: name.to_string(),
                        project_id: ProjectId(1),
                        target_id: Some(TargetId(1)),
                        stacks: Vec::new(),
                        card: None,
                        document: document(name),
                        files,
                        preview,
                        saved_from: None,
                    },
                    "ana",
                    100,
                )
                .unwrap()
            else {
                panic!("created");
            };
            record.id
        };
        let iris = create(
            "Iris",
            vec![
                uses(HISTORY_ROLE, &history, "history.json"),
                uses("layer:7f3a/image", &layer, "nebula.tif"),
            ],
            Some(preview.clone()),
        );
        save(
            &store,
            &iris,
            1,
            "Iris, second",
            vec![
                uses(HISTORY_ROLE, &later_history, "history.json"),
                uses("layer:7f3a/image", &layer, "nebula.tif"),
            ],
        );
        store
            .add_export(
                &iris,
                NewExport {
                    sha256: export.clone(),
                    revision: 2,
                    name: "Iris.tif".to_string(),
                    format: "tif".to_string(),
                    preview: None,
                },
                "ana",
                300,
            )
            .unwrap();
        let veil = create("Veil", Vec::new(), None);
        Pictures {
            store,
            iris,
            veil,
            history,
            later_history,
            layer,
            export,
            preview,
        }
    }

    fn back_up(setup: &Setup, plan: &BackupPlan, folder: &str) -> Written {
        write(
            plan,
            &setup.root.join(folder),
            Trigger::Manual,
            moment(0),
            &Hooks::quiet(),
        )
        .unwrap()
    }

    /// Unpacks a catalog's Studio folder from the archive, as a restore by
    /// hand does.
    fn restored(setup: &Setup, written: &Written, into: &str) -> StudioDocuments {
        let folder = setup.root.join(into);
        for (name, bytes) in entries(&written.path) {
            if let Some(relative) = name.strip_prefix("catalogs/imaging-rig/studio/") {
                let path = relative
                    .split('/')
                    .fold(folder.clone(), |path, part| path.join(part));
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, bytes).unwrap();
            }
        }
        StudioDocuments::at(folder)
    }

    #[test]
    fn a_full_backup_holds_studio_pictures_and_lists_their_image_files_as_left_out() {
        let setup = setup();
        let pictures = pictures(&setup);
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        let studio_bytes: u64 = plan
            .items
            .iter()
            .filter(|item| item.role.is_studio())
            .map(|item| item.bytes)
            .sum();
        assert!(studio_bytes > 0, "the size estimate counts the Studio data");
        let written = back_up(&setup, &plan, "backups");
        assert!(
            written.manifest.problems.len() == 1,
            "only the unreachable catalog: {:?}",
            written.manifest.problems
        );
        assert!(!written.settings_incomplete);

        // Records, revisions and both history files, laid out as the
        // Studio folder is.
        let files = entries(&written.path);
        let studio: Vec<&str> = files
            .keys()
            .filter_map(|name| name.strip_prefix("catalogs/imaging-rig/studio/"))
            .collect();
        let mut expected = vec![
            format!("{}/record.json", pictures.iris),
            format!("{}/revisions/1.json", pictures.iris),
            format!("{}/revisions/2.json", pictures.iris),
            format!("{}/record.json", pictures.veil),
            format!("{}/revisions/1.json", pictures.veil),
            format!("files/{}", pictures.history),
            format!("files/{}", pictures.later_history),
        ];
        expected.sort();
        assert_eq!(studio, expected);
        assert_eq!(
            files[&format!("catalogs/imaging-rig/studio/files/{}", pictures.history)],
            b"history: one step"
        );
        // Each is in the manifest with its hash, size and source.
        for name in &expected {
            let path = format!("catalogs/imaging-rig/studio/{name}");
            let listed = written
                .manifest
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap_or_else(|| panic!("{path} in the manifest"));
            assert_eq!(listed.sha256, sha(&files[&path]));
            assert_eq!(listed.bytes, files[&path].len() as u64);
            assert_eq!(listed.catalog_id.as_deref(), Some("imaging-rig"));
            assert!(
                listed
                    .source
                    .starts_with(&pictures.store.folder().display().to_string()),
                "{}",
                listed.source
            );
        }
        let rig = &written.manifest.catalogs[0];
        assert_eq!(
            rig.studio_folder.as_deref(),
            Some(pictures.store.folder().display().to_string().as_str())
        );
        assert_eq!(written.manifest.catalogs[1].studio_folder, None);

        // The image files are left out and listed once each.
        let mut left_out: Vec<(&str, &str, Option<u64>)> = written
            .manifest
            .studio_left_out
            .iter()
            .map(|file| (file.what.as_str(), file.sha256.as_str(), file.bytes))
            .collect();
        left_out.sort();
        let mut expected_left_out = vec![
            ("export", pictures.export.as_str(), Some(8192)),
            ("layer:7f3a/image", pictures.layer.as_str(), Some(4096)),
            ("preview", pictures.preview.as_str(), Some(13)),
        ];
        expected_left_out.sort();
        assert_eq!(left_out, expected_left_out);
        let export = written
            .manifest
            .studio_left_out
            .iter()
            .find(|file| file.what == "export")
            .unwrap();
        assert_eq!(export.name.as_deref(), Some("Iris.tif"));
        assert_eq!(export.document_name, "Iris");
        assert_eq!(
            export.source,
            pictures
                .store
                .file_path(&pictures.export)
                .unwrap()
                .display()
                .to_string()
        );
        for sha in [&pictures.layer, &pictures.export, &pictures.preview] {
            assert!(!files.contains_key(&format!("catalogs/imaging-rig/studio/files/{sha}")));
        }

        // A restore by hand lists both pictures and reads their latest
        // revisions and the history.
        let restored = restored(&setup, &written, "restored-studio");
        let listed = restored.list(None, None).unwrap();
        let mut names: Vec<(&str, u32)> = listed
            .iter()
            .map(|summary| (summary.name.as_str(), summary.revision))
            .collect();
        names.sort();
        assert_eq!(names, vec![("Iris", 2), ("Veil", 1)]);
        let latest = restored.revision(&pictures.iris, 2).unwrap().unwrap();
        assert_eq!(
            psf_studio_core::studio::Document::from_json(&latest)
                .unwrap()
                .name,
            "Iris, second"
        );
        assert!(restored.revision(&pictures.veil, 1).unwrap().is_some());
        assert!(restored.has_file(&pictures.later_history).unwrap());
        assert!(!restored.has_file(&pictures.export).unwrap());
        let record = restored.record(&pictures.iris).unwrap().unwrap();
        assert_eq!(
            record.exports[0].name, "Iris.tif",
            "the record still names the export"
        );
        // The restored folder takes the next save.
        save(&restored, &pictures.veil, 1, "Veil, second", Vec::new());
    }

    #[test]
    fn a_full_backup_holds_the_pictures_of_fused_projects() {
        let setup = setup();
        let pictures = pictures_of(&setup, "fusion");
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        let written = back_up(&setup, &plan, "backups");
        let files = entries(&written.path);
        for name in [
            format!("{}/record.json", pictures.iris),
            format!("{}/revisions/2.json", pictures.iris),
            format!("files/{}", pictures.history),
        ] {
            assert!(
                files.contains_key(&format!("catalogs/fusion/studio/{name}")),
                "{name}"
            );
        }
    }

    #[test]
    fn a_full_backup_holds_finished_pictures_without_their_originals() {
        use psf_guard_finished_pictures::model::{
            Drawn, FinishedPicture, FinishedPictureId, ProjectKey,
        };
        use psf_guard_finished_pictures::store::{NewFile, PictureStore};
        let setup = setup();
        let folder =
            psf_guard_core::server_files::finished_pictures_path(&setup.locations.registry);
        let store = PictureStore::at(folder);
        let incoming = store.incoming().unwrap();
        std::fs::write(incoming.path(), b"the original").unwrap();
        let picture = FinishedPicture {
            id: FinishedPictureId::new(),
            of: ProjectKey {
                catalog: "rig".into(),
                project: "one".into(),
            },
            revision: 1,
            name: "Final".into(),
            file: None,
            studio: None,
            added_at: 0,
            added_by: "this computer".into(),
            drawn: None,
            place: None,
            problem: None,
        };
        let file = NewFile {
            incoming,
            name: "Final.png".into(),
            extension: "png",
        };
        let id = store.add(picture, Some(file)).unwrap().id;
        let stored = store.write_drawn(id, 1, b"the image drawn").unwrap();
        store
            .finish(id, 1, None, |picture| {
                picture.drawn = Some(Drawn {
                    stored,
                    width: 4,
                    height: 3,
                    full_width: 40,
                    full_height: 30,
                });
            })
            .unwrap();

        let full = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        let files = entries(&back_up(&setup, &full, "backups").path);
        let names: Vec<_> = files
            .keys()
            .filter(|name| name.starts_with("finished-pictures/"))
            .cloned()
            .collect();
        assert_eq!(
            names,
            ["drawn-1.jpg", "record.json"].map(|name| format!("finished-pictures/{id}/{name}"))
        );
        let settings = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
        assert!(!settings
            .items
            .iter()
            .any(|item| item.role == FileRole::FinishedPicture));
    }

    #[test]
    fn a_settings_only_backup_holds_no_studio_data() {
        let setup = setup();
        pictures(&setup);
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Meta, false);
        assert!(!plan.items.iter().any(|item| item.role.is_studio()));
        let written = back_up(&setup, &plan, "backups");
        assert!(entries(&written.path)
            .keys()
            .all(|name| !name.contains("/studio/")));
        assert!(written.manifest.studio_left_out.is_empty());
        assert!(written
            .manifest
            .catalogs
            .iter()
            .all(|catalog| catalog.studio_folder.is_none()));
    }

    #[test]
    fn a_catalog_with_no_studio_pictures_adds_nothing() {
        let setup = setup();
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        assert!(!plan.items.iter().any(|item| item.role.is_studio()));
        let written = back_up(&setup, &plan, "backups");
        assert!(entries(&written.path)
            .keys()
            .all(|name| !name.contains("/studio")));
        let manifest = serde_json::to_value(&written.manifest).unwrap();
        assert!(manifest.get("studio_left_out").is_none());
        assert!(manifest["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|catalog| catalog.get("studio_folder").is_none()));
    }

    /// A chosen Studio folder that is not there, on a drive that is not
    /// connected, is a problem of the backup and not a catalog without
    /// pictures.
    #[test]
    fn a_chosen_studio_folder_that_is_not_there_is_a_problem_of_the_backup() {
        let mut setup = setup();
        let missing = setup.locations.registry.with_file_name("not-connected");
        setup.registry.databases[0].studio_dir = Some(missing.display().to_string());
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        let problem = plan.catalogs[0].problem.as_deref().unwrap_or_default();
        assert!(problem.contains("PSF Studio folder"), "{problem}");
        assert!(problem.contains("not-connected"), "{problem}");
    }

    #[test]
    fn a_record_in_the_archive_names_only_revisions_the_archive_holds() {
        let setup = setup();
        let pictures = pictures(&setup);
        let plan = plan(&setup.locations, &setup.registry, BackupScope::Full, false);
        // Between the plan and the copy, PSF Studio saves Iris again, the
        // server drops Iris's first revision, and a person deletes Veil.
        save(
            &pictures.store,
            &pictures.iris,
            2,
            "Iris, third",
            Vec::new(),
        );
        let iris = pictures.store.folder().join(&pictures.iris);
        let mut record = pictures.store.record(&pictures.iris).unwrap().unwrap();
        record.revisions.remove(0);
        std::fs::write(
            iris.join("record.json"),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        std::fs::remove_file(iris.join("revisions").join("1.json")).unwrap();
        assert!(pictures.store.delete(&pictures.veil, 400).unwrap());

        let written = back_up(&setup, &plan, "backups");
        assert_eq!(
            written.manifest.problems.len(),
            1,
            "a picture that changed is not a problem: {:?}",
            written.manifest.problems
        );
        let restored = restored(&setup, &written, "restored-studio");
        let listed = restored.list(None, None).unwrap();
        assert_eq!(listed.len(), 1, "Veil was deleted");
        let record = restored.record(&pictures.iris).unwrap().unwrap();
        let revisions: Vec<u32> = record
            .revisions
            .iter()
            .map(|revision| revision.revision)
            .collect();
        assert_eq!(
            revisions,
            vec![2],
            "not the dropped revision, nor the one saved after the plan"
        );
        for revision in &record.revisions {
            assert!(restored
                .revision(&pictures.iris, revision.revision)
                .unwrap()
                .is_some());
            for file in revision.files.iter().filter(|file| file.is_project_data()) {
                assert!(restored.has_file(&file.sha256).unwrap());
            }
        }
        assert_eq!(record.exports.len(), 1, "the export of revision 2 stays");
        assert!(!restored
            .folder()
            .join(&pictures.veil)
            .join("record.json")
            .exists());
    }

    #[test]
    fn only_the_history_role_is_project_data() {
        assert!(uses(HISTORY_ROLE, "a", "history.json").is_project_data());
        for role in ["edited", "layer:7f3a/image", "a role added later"] {
            assert!(!uses(role, "a", "x").is_project_data(), "{role}");
        }
    }
}
