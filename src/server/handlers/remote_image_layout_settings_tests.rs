use super::*;

fn legacy_target_tree_entry() -> psf_guard_core::db_registry::DbEntry {
    psf_guard_core::db_registry::DbEntry {
        ts_sync: None,
        id: "catalog".into(),
        name: "Catalog".into(),
        db_path: "catalog.sqlite".into(),
        image_dirs: vec!["images".into()],
        reject_archive: None,
        remote_image_upload: Some(psf_guard_core::db_registry::RemoteImageUploadConfig {
            placement: psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree,
            ..Default::default()
        }),
        export_dir: None,
        process_dir: None,
        studio_dir: None,
        autoimport: None,
        scan_rules: None,
        analyze_new_frames: false,
        pair_calibrated_copies: true,
        scan_calibrated_copies: false,
        processing_overrides: None,
    }
}

fn update() -> RemoteImageUploadUpdate {
    RemoteImageUploadUpdate {
        enabled: false,
        image_directory: None,
        token: None,
        sync_enabled: None,
        peer_sync_enabled: None,
        clear_token: false,
        placement: Some(psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree),
        directory_template: None,
        rescan_directory_layout: false,
        directory_template_source: None,
    }
}

fn catalog_matched_entry() -> psf_guard_core::db_registry::DbEntry {
    let mut entry = legacy_target_tree_entry();
    // Disabled, like the test request: enabling needs a token, and the
    // enabled flag flipping is itself a reason to scan.
    entry.remote_image_upload = Some(psf_guard_core::db_registry::RemoteImageUploadConfig {
        enabled: false,
        image_dir: "images".into(),
        placement: psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree,
        directory_layout: Some(
            psf_guard_core::db_registry::RemoteImageUploadDirectoryLayout {
                template: "Camera/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%".into(),
                fallback_template: "%YEAR%/%TARGET%/%NIGHT%/%TYPE%".into(),
                source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog,
                samples: 157,
            },
        ),
        ..Default::default()
    });
    entry
}

fn detected(
    template: &str,
    samples: usize,
) -> psf_guard_sync::remote_upload_layout::DetectedDirectoryLayout {
    psf_guard_sync::remote_upload_layout::DetectedDirectoryLayout {
        template: template.into(),
        samples,
    }
}

#[test]
fn a_first_target_tree_save_still_scans_the_catalog() {
    // The desktop form sends `preset` on every save that has no match yet
    // (there is nothing else to send), so that must not suppress the
    // first detection, and the detection must still win: the preset was
    // only what the form showed by default.
    let mut previous_flat = legacy_target_tree_entry();
    previous_flat
        .remote_image_upload
        .as_mut()
        .unwrap()
        .placement = psf_guard_core::db_registry::RemoteImageUploadPlacement::Flat;
    let mut entry = previous_flat.clone();
    let mut request = update();
    request.directory_template = Some("%TARGET%/%TYPE%/%FILTER%".into());
    request.directory_template_source =
        Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset);
    // The form only says `preset` for a layout the person touched, so on
    // this first switch the pick holds against the scan.
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    assert!(chosen, "a touched pick holds even on the first switch");
    adopt_detected_layout(
        entry.remote_image_upload.as_mut().unwrap(),
        Some(detected("%YEAR%/%TARGET%/%NIGHT%/%TYPE%", 40)),
        chosen,
    );
    assert_eq!(
        entry
            .remote_image_upload
            .as_ref()
            .unwrap()
            .directory_template(),
        "%TARGET%/%TYPE%/%FILTER%"
    );

    // An older client, or an untouched form, sends no source: on the
    // first switch the detection still decides.
    let mut entry = previous_flat.clone();
    let mut request = update();
    request.directory_template = Some("%TARGET%/%TYPE%/%FILTER%".into());
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    assert!(
        !chosen,
        "without a source there is no way to tell a pick from the default"
    );
    assert_eq!(
        entry
            .remote_image_upload
            .as_ref()
            .unwrap()
            .directory_template(),
        "%TARGET%/%TYPE%/%FILTER%",
        "until the scan reports, the preset is in force"
    );
    assert!(
        remote_image_layout_needs_scan(&previous_flat, &entry, Some(&request)),
        "switching to the catalog tree is what triggers detection"
    );
    let config = entry.remote_image_upload.as_mut().unwrap();
    // The first detection wins, with the preset kept as the fallback.
    adopt_detected_layout(
        config,
        Some(detected("%YEAR%/%TARGET%/%NIGHT%/%TYPE%", 40)),
        chosen,
    );
    assert_eq!(
        config.directory_template(),
        "%YEAR%/%TARGET%/%NIGHT%/%TYPE%"
    );
    assert_eq!(
        config.directory_layout.as_ref().unwrap().fallback_template,
        "%TARGET%/%TYPE%/%FILTER%"
    );
    // An empty scan returns a catalog match to its fallback.
    adopt_detected_layout(config, None, false);
    assert_eq!(config.directory_template(), "%TARGET%/%TYPE%/%FILTER%");
}

#[test]
fn the_form_echoing_a_legacy_entry_leaves_it_legacy() {
    // A target_tree entry with no layout at all is summarized as the
    // default template with source `preset`, which the form echoes on
    // every save. That echo must not create an explicit layout: one
    // moves calibration frames from BIAS/ to the template's tree.
    let mut entry = legacy_target_tree_entry();
    let mut request = update();
    request.directory_template =
        Some(psf_guard_core::db_registry::DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE.into());
    request.directory_template_source =
        Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset);
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    assert!(!chosen);
    assert!(entry
        .remote_image_upload
        .unwrap()
        .directory_layout
        .is_none());
}

#[test]
fn an_explicit_rescan_beats_a_layout_in_force() {
    // A Preset layout is in force and the form is in preset mode, so the
    // save says `preset` with the same template; the person also clicked
    // Rescan. The rescan is the later wish and its result is adopted.
    let mut entry = legacy_target_tree_entry();
    entry.remote_image_upload.as_mut().unwrap().directory_layout = Some(
        psf_guard_core::db_registry::RemoteImageUploadDirectoryLayout {
            template: "%TARGET%/%DATE%/%TYPE%".into(),
            fallback_template: "%TARGET%/%DATE%/%TYPE%".into(),
            source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset,
            samples: 0,
        },
    );
    let mut request = update();
    request.directory_template = Some("%TARGET%/%DATE%/%TYPE%".into());
    request.directory_template_source =
        Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset);
    request.rescan_directory_layout = true;
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    assert!(!chosen, "the same template is no new choice");
    let config = entry.remote_image_upload.as_mut().unwrap();
    adopt_detected_layout(
        config,
        Some(detected("%YEAR%/%TARGET%/%NIGHT%/%TYPE%", 12)),
        chosen && !request.rescan_directory_layout,
    );
    assert_eq!(
        config.directory_template(),
        "%YEAR%/%TARGET%/%NIGHT%/%TYPE%"
    );
    assert_eq!(
        config.directory_layout.as_ref().unwrap().fallback_template,
        "%TARGET%/%DATE%/%TYPE%"
    );
}

#[test]
fn an_older_client_echoing_the_fallback_changes_nothing() {
    // The summary hands the fallback back as `directory_template`; a
    // client from before the source field re-sends it on unrelated
    // saves. That is not a choice.
    let mut entry = catalog_matched_entry();
    let mut request = update();
    request.directory_template = Some("%YEAR%/%TARGET%/%NIGHT%/%TYPE%".into());
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    assert!(!chosen);
    let layout = entry.remote_image_upload.unwrap().directory_layout.unwrap();
    assert_eq!(
        layout.source,
        psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog
    );
    assert_eq!(layout.samples, 157);
}

#[test]
fn a_chosen_layout_replaces_the_catalog_match_and_is_not_scanned_away() {
    // #399: the person chose Custom over a wrong catalog match, and the
    // save filed the custom layout as the fallback while the catalog
    // match stayed in force, then re-scanned and kept it that way.
    let previous = catalog_matched_entry();
    let mut entry = catalog_matched_entry();
    let mut request = update();
    request.placement = Some(psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree);
    request.directory_template = Some("%CAMERA%/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%".into());
    request.directory_template_source =
        Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset);
    apply_remote_image_upload_update(&mut entry, &request).unwrap();

    let config = entry.remote_image_upload.as_ref().unwrap();
    let layout = config.directory_layout.as_ref().unwrap();
    assert_eq!(
        layout.template,
        "%CAMERA%/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%"
    );
    assert_eq!(layout.fallback_template, layout.template);
    assert_eq!(
        layout.source,
        psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset
    );
    assert_eq!(config.directory_template(), layout.template);
    assert!(
        !remote_image_layout_needs_scan(&previous, &entry, Some(&request)),
        "a layout change alone is no reason to scan"
    );
    // Even with a rescan queued in the same save, the scan's result does
    // not climb back over the layout the person just chose.
    let mut entry = catalog_matched_entry();
    request.rescan_directory_layout = true;
    let chosen = apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_mut().unwrap();
    adopt_detected_layout(
        config,
        Some(detected(
            "Camera/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%",
            157,
        )),
        chosen,
    );
    assert_eq!(
        config.directory_template(),
        "%CAMERA%/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%"
    );

    // The same choice without naming its source is still a choice: the
    // template differs from the one in force.
    let mut entry = catalog_matched_entry();
    let mut request = update();
    request.directory_template = Some("%TARGET%/%NIGHT%/%TYPE%".into());
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let layout = entry.remote_image_upload.unwrap().directory_layout.unwrap();
    assert_eq!(layout.template, "%TARGET%/%NIGHT%/%TYPE%");
    assert_eq!(
        layout.source,
        psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset
    );
}

#[test]
fn keeping_match_catalog_ignores_any_template_sent_along() {
    let previous = catalog_matched_entry();
    let mut entry = catalog_matched_entry();
    let mut request = update();
    request.directory_template = Some("%TARGET%/%DATE%/%TYPE%".into());
    request.directory_template_source =
        Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog);
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    let layout = config.directory_layout.as_ref().unwrap();
    assert_eq!(
        layout.template,
        "Camera/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%"
    );
    assert_eq!(layout.fallback_template, "%YEAR%/%TARGET%/%NIGHT%/%TYPE%");
    assert_eq!(layout.samples, 157);
    assert!(
        !remote_image_layout_needs_scan(&previous, &entry, Some(&request)),
        "nothing changed, so nothing to rescan"
    );
}

#[test]
fn unrelated_save_preserves_legacy_layout_and_skips_the_tree_scan() {
    let previous = legacy_target_tree_entry();
    let mut updated = previous.clone();
    apply_remote_image_upload_update(&mut updated, &update()).unwrap();

    assert!(updated
        .remote_image_upload
        .as_ref()
        .unwrap()
        .directory_layout
        .is_none());
    assert!(!remote_image_layout_needs_scan(
        &previous,
        &updated,
        Some(&update())
    ));

    let mut rescan = update();
    rescan.rescan_directory_layout = true;
    assert!(remote_image_layout_needs_scan(
        &previous,
        &updated,
        Some(&rescan)
    ));
}

#[test]
fn a_failed_or_empty_scan_returns_a_catalog_layout_to_its_preset() {
    let mut config = psf_guard_core::db_registry::RemoteImageUploadConfig {
        directory_layout: Some(
            psf_guard_core::db_registry::RemoteImageUploadDirectoryLayout {
                template: "%YEAR%/%TARGET%/%NIGHT%/%TYPE%".into(),
                fallback_template: "%TARGET%/%DATE%/%TYPE%".into(),
                source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog,
                samples: 42,
            },
        ),
        ..Default::default()
    };

    reset_catalog_directory_layout(&mut config);

    let layout = config.directory_layout.unwrap();
    assert_eq!(layout.template, "%TARGET%/%DATE%/%TYPE%");
    assert_eq!(layout.fallback_template, "%TARGET%/%DATE%/%TYPE%");
    assert_eq!(
        layout.source,
        psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset
    );
    assert_eq!(layout.samples, 0);
}

#[test]
fn a_missing_receive_folder_blocks_only_changes_that_need_it() {
    // Uploads on, with a receive folder that is gone now (a drive not
    // mounted). The setting stays on and other changes still save.
    let mut entry = legacy_target_tree_entry();
    entry.image_dirs = vec!["/psf-guard-test/not-mounted".into()];
    entry.remote_image_upload = Some(psf_guard_core::db_registry::RemoteImageUploadConfig {
        enabled: true,
        sync_enabled: true,
        image_dir: "/psf-guard-test/not-mounted".into(),
        ..Default::default()
    });
    entry
        .remote_image_upload
        .as_mut()
        .unwrap()
        .add_client(
            "Observatory",
            "psfrc_observatory_credential_0123456789",
            psf_guard_core::db_registry::RemoteClientKind::Plugin,
        )
        .unwrap();
    let mut request = update();
    request.enabled = true;
    request.placement = None;
    request.image_directory = Some("/psf-guard-test/not-mounted".into());
    request.sync_enabled = Some(false);
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    assert!(!config.sync_enabled);
    assert!(config.enabled, "uploads stay on");

    // Turning uploads on again checks the folder.
    entry.remote_image_upload.as_mut().unwrap().enabled = false;
    assert!(apply_remote_image_upload_update(&mut entry, &request).is_err());
}

#[test]
fn the_plugins_grant_and_the_peers_grant_change_alone() {
    use psf_guard_core::db_registry::RemoteClientKind;
    // A registry from before the grants were split: one switch, on, with
    // the remote API key set and a plugin paired.
    let mut entry = legacy_target_tree_entry();
    let mut config = psf_guard_core::db_registry::RemoteImageUploadConfig {
        sync_enabled: true,
        ..Default::default()
    };
    config.set_token("legacy-manual-key-0123456789").unwrap();
    let plugin = config
        .add_client(
            "Observatory",
            "psfrc_observatory_credential_0123456789",
            RemoteClientKind::Plugin,
        )
        .unwrap();
    assert_eq!(config.peer_sync_enabled, None);
    entry.remote_image_upload = Some(config);
    let mut request = update();
    request.placement = None;

    // Turning the plugins' grant off leaves the key's grant as it was.
    request.sync_enabled = Some(false);
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    assert!(!config.sync_allowed_for(&plugin));
    assert!(config.sync_allowed_for(psf_guard_core::db_registry::LEGACY_KEY_HOLDER));

    // And the reverse.
    request.sync_enabled = Some(true);
    request.peer_sync_enabled = Some(false);
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    assert!(config.sync_allowed_for(&plugin));
    assert!(!config.sync_allowed_for(psf_guard_core::db_registry::LEGACY_KEY_HOLDER));

    // Removing the key leaves the paired plugin working, and the peers'
    // grant cannot turn on with nothing to use it.
    request.sync_enabled = None;
    request.peer_sync_enabled = None;
    request.clear_token = true;
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    assert!(!config.legacy_key_configured());
    assert!(!config.token_matches("legacy-manual-key-0123456789"));
    assert!(config.token_matches("psfrc_observatory_credential_0123456789"));
    request.clear_token = false;
    request.peer_sync_enabled = Some(true);
    assert!(apply_remote_image_upload_update(&mut entry, &request).is_err());
}

#[test]
fn the_key_can_be_removed_when_it_is_the_only_credential_and_sync_is_on() {
    // A database from before pairing: the key, scheduler sync on, nothing
    // paired. Settings sends the stored grants back with every save.
    let mut entry = legacy_target_tree_entry();
    let mut config = psf_guard_core::db_registry::RemoteImageUploadConfig {
        sync_enabled: true,
        ..Default::default()
    };
    config.set_token("legacy-manual-key-0123456789").unwrap();
    entry.remote_image_upload = Some(config);
    let mut request = update();
    request.placement = None;
    request.sync_enabled = Some(true);
    request.peer_sync_enabled = Some(true);
    request.clear_token = true;
    apply_remote_image_upload_update(&mut entry, &request).unwrap();
    let config = entry.remote_image_upload.as_ref().unwrap();
    assert!(!config.token_is_configured());
    assert!(!config.token_matches("legacy-manual-key-0123456789"));
}
