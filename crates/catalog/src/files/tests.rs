//! The file caches on their own, with no server.

use super::*;
use psf_stacking::ids::ImageId;

#[test]
fn delayed_arrival_probe_backs_off_expires_and_requires_stability() {
    let tmp = tempfile::tempdir().unwrap();
    let files = CatalogFiles::new();
    files.register_remote_image_arrivals(&[RemoteArrival {
        id: psf_stacking::ids::ImageId(500),
        project_id: psf_stacking::ids::ProjectId(42),
        target_id: psf_stacking::ids::TargetId(84),
        acquired_date: Some(12_345),
    }]);

    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::Probe
    );
    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::Wait
    );
    {
        let mut pending = files.delayed_remote_images.lock().unwrap();
        pending.get_mut(&ImageId(500)).unwrap().next_probe_at = Instant::now();
    }
    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::Probe
    );

    let source = tmp.path().join("arriving.fits");
    std::fs::write(&source, b"first observation").unwrap();
    assert!(!files.delayed_source_is_stable(ImageId(500), &source));
    assert!(files.delayed_source_is_stable(ImageId(500), &source));
    std::fs::write(&source, b"the source grew after a pause").unwrap();
    assert!(!files.delayed_source_is_stable(ImageId(500), &source));

    files
        .delayed_remote_images
        .lock()
        .unwrap()
        .get_mut(&ImageId(500))
        .unwrap()
        .expires_at = Instant::now();
    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::NotPending
    );
    assert!(files.requires_delayed_file_identity(ImageId(500)));
    assert!(files.delayed_source_is_stable(ImageId(500), &source));
    assert!(files.requires_delayed_file_identity(ImageId(500)));
}

#[test]
fn delayed_batch_claim_is_bounded_fair_and_does_not_advance_deferred_ids() {
    let files = CatalogFiles::new();
    let changed: Vec<_> = (1..=10)
        .map(|id| RemoteArrival {
            id: ImageId(id),
            project_id: psf_stacking::ids::ProjectId(42),
            target_id: psf_stacking::ids::TargetId(84),
            acquired_date: Some(12_345 + i64::from(id)),
        })
        .collect();
    files.register_remote_image_arrivals(&changed);
    let ids: Vec<ImageId> = (1..=10).map(ImageId).collect();

    let first = files.delayed_file_probes_for_batch(&ids, 8);
    let first_probes: HashSet<ImageId> = first
        .iter()
        .filter_map(|(&id, &probe)| (probe == DelayedFileProbe::Probe).then_some(id))
        .collect();
    assert_eq!(first_probes.len(), 8);

    let second = files.delayed_file_probes_for_batch(&ids, 8);
    let second_probes: HashSet<ImageId> = second
        .iter()
        .filter_map(|(&id, &probe)| (probe == DelayedFileProbe::Probe).then_some(id))
        .collect();
    assert_eq!(second_probes.len(), 2);
    assert!(first_probes.is_disjoint(&second_probes));
}

#[test]
fn delayed_completion_does_not_remove_a_concurrently_reregistered_arrival() {
    let tmp = tempfile::tempdir().unwrap();
    let files = CatalogFiles::new();
    let changed = [RemoteArrival {
        id: psf_stacking::ids::ImageId(500),
        project_id: psf_stacking::ids::ProjectId(42),
        target_id: psf_stacking::ids::TargetId(84),
        acquired_date: Some(12_345),
    }];
    let source = tmp.path().join("arriving.fits");
    std::fs::write(&source, b"complete").unwrap();
    files.register_remote_image_arrivals(&changed);
    assert!(!files.delayed_source_is_stable(ImageId(500), &source));
    assert!(files.delayed_source_is_stable(ImageId(500), &source));

    files.register_remote_image_arrivals(&changed);
    assert!(!files.complete_delayed_file_probe(ImageId(500), &source));
    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::Probe
    );
}

#[test]
fn delayed_completion_stops_polling_but_retains_identity_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let files = CatalogFiles::new();
    let changed = [RemoteArrival {
        id: psf_stacking::ids::ImageId(500),
        project_id: psf_stacking::ids::ProjectId(42),
        target_id: psf_stacking::ids::TargetId(84),
        acquired_date: Some(12_345),
    }];
    let source = tmp.path().join("arriving.fits");
    std::fs::write(&source, b"complete").unwrap();
    files.register_remote_image_arrivals(&changed);
    assert!(!files.delayed_source_is_stable(ImageId(500), &source));
    assert!(files.delayed_source_is_stable(ImageId(500), &source));

    assert!(files.complete_delayed_file_probe(ImageId(500), &source));
    assert_eq!(
        files.delayed_file_probe(ImageId(500)),
        DelayedFileProbe::NotPending
    );
    assert!(files.requires_delayed_file_identity(ImageId(500)));
}

#[test]
fn old_refresh_cannot_publish_after_organization() {
    let mut cache = FileCheckCache::new();
    cache.organization_revision = 1;
    cache.mark_refresh_started();
    let cache = RwLock::new(cache);
    let additions = RwLock::new(HashMap::new());
    publish_file_check_cache(
        &cache,
        &additions,
        HashMap::from([(psf_stacking::ids::ProjectId(1), true)]),
        HashMap::from([(psf_stacking::ids::ProjectId(1), 99)]),
        HashMap::from([(psf_stacking::ids::TargetId(1), true)]),
        0,
    );
    let mut cache = cache.write().unwrap();
    cache.mark_refresh_completed();
    assert!(!cache.has_initial_data);
    assert!(!cache.refresh_in_progress);
    assert!(cache.projects_with_files.is_empty());
    assert!(cache.targets_with_files.is_empty());
}

#[test]
fn cache_publication_keeps_live_late_additions_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("images");
    std::fs::create_dir_all(&root).unwrap();
    let stale = DirectoryTree::build(&root).unwrap();
    let live = root.join("late.fits");
    let deleted = root.join("deleted.fits");
    std::fs::write(&live, b"live").unwrap();
    std::fs::write(&deleted, b"gone soon").unwrap();

    let cache = RwLock::new(None);
    let additions = RwLock::new(HashSet::from([live.clone(), deleted.clone()]));
    std::fs::remove_file(&deleted).unwrap();
    let published = publish_directory_tree_cache(&cache, &additions, stale);
    assert!(published.contains_path(&live));
    assert!(!published.contains_path(&deleted));

    let file_cache = RwLock::new(FileCheckCache::new());
    let file_additions = RwLock::new(HashMap::from([(
        (
            psf_stacking::ids::ProjectId(7),
            psf_stacking::ids::TargetId(3),
        ),
        FileCheckAddition {
            has_files: true,
            latest_image_date: Some(99),
        },
    )]));
    publish_file_check_cache(
        &file_cache,
        &file_additions,
        HashMap::from([(psf_stacking::ids::ProjectId(7), false)]),
        HashMap::new(),
        HashMap::from([(psf_stacking::ids::TargetId(3), false)]),
        0,
    );
    let file_cache = file_cache.read().unwrap();
    assert_eq!(
        file_cache
            .projects_with_files
            .get(&psf_stacking::ids::ProjectId(7)),
        Some(&true)
    );
    assert_eq!(
        file_cache
            .targets_with_files
            .get(&psf_stacking::ids::TargetId(3)),
        Some(&true)
    );
    assert_eq!(
        file_cache
            .project_latest_image_dates
            .get(&psf_stacking::ids::ProjectId(7)),
        Some(&99)
    );
}

#[test]
fn remote_file_identity_changes_for_same_size_preserved_mtime_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mapped.fits");
    let replacement = directory.path().join("replacement.fits");
    std::fs::write(&path, b"original").unwrap();
    let original_metadata = std::fs::metadata(&path).unwrap();
    let original_mtime = original_metadata.modified().unwrap();
    let before = remote_image_file_identity(&path).unwrap();

    std::fs::write(&replacement, b"replaced").unwrap();
    std::fs::set_times(
        &replacement,
        std::fs::FileTimes::new().set_modified(original_mtime),
    )
    .unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(&replacement, &path).unwrap();

    let after_metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(after_metadata.modified().unwrap(), original_mtime);
    let after = remote_image_file_identity(&path).unwrap();
    assert_ne!(before, after);
}

#[cfg(windows)]
#[test]
fn remote_file_identity_changes_for_in_place_write_with_preserved_mtime() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mapped.fits");
    std::fs::write(&path, b"original").unwrap();
    let original_metadata = std::fs::metadata(&path).unwrap();
    let original_mtime = original_metadata.modified().unwrap();
    let before = remote_image_file_identity(&path).unwrap();

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&path, b"replaced").unwrap();
    std::fs::set_times(
        &path,
        std::fs::FileTimes::new().set_modified(original_mtime),
    )
    .unwrap();

    let after_metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(after_metadata.modified().unwrap(), original_mtime);
    let after = remote_image_file_identity(&path).unwrap();
    assert_eq!(before.file_index, after.file_index);
    assert_eq!(before.creation_time, after.creation_time);
    assert_ne!(before.change_time, after.change_time);
    assert_ne!(before, after);
}

#[test]
fn remote_image_verifications_are_bounded() {
    let files = CatalogFiles::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mapped.fits");
    std::fs::write(&path, b"fixture").unwrap();
    let identity = remote_image_file_identity(&path).unwrap();

    for image_id in 0..=MAX_REMOTE_IMAGE_VERIFICATIONS {
        let mut image_identity = identity.clone();
        image_identity.len = image_id as u64;
        files.record_remote_image_verification(
            ImageId(image_id as i32),
            image_identity,
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        );
    }

    let newest_image_id = MAX_REMOTE_IMAGE_VERIFICATIONS as i32;
    let stale_key = {
        let verifications = lock_recover(&files.remote_image_verifications);
        assert_eq!(verifications.len(), MAX_REMOTE_IMAGE_VERIFICATIONS);
        let newest = verifications.get(&ImageId(newest_image_id)).unwrap();
        let file_verifications = lock_recover(&files.remote_file_verifications);
        assert_eq!(file_verifications.len(), MAX_REMOTE_FILE_VERIFICATIONS);
        assert!(verifications.values().all(|verification| {
            file_verifications.contains(&RemoteImageVerificationKey {
                identity: verification.identity.clone(),
                expected_sha256: verification.expected_sha256.clone(),
            })
        }));
        RemoteImageVerificationKey {
            identity: newest.identity.clone(),
            expected_sha256: newest.expected_sha256.clone(),
        }
    };

    let mut replacement_identity = identity;
    replacement_identity.len = (MAX_REMOTE_IMAGE_VERIFICATIONS + 1) as u64;
    let replacement_sha = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
    files.record_remote_image_verification(
        ImageId(newest_image_id),
        replacement_identity.clone(),
        replacement_sha,
    );

    let file_verifications = lock_recover(&files.remote_file_verifications);
    assert!(!file_verifications.contains(&stale_key));
    assert!(file_verifications.contains(&RemoteImageVerificationKey {
        identity: replacement_identity,
        expected_sha256: replacement_sha.to_string(),
    }));
}
