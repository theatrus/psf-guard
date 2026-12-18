//! Tests of a stack's key.

use super::*;
use crate::calibration::tests::*;
use crate::calibration::*;

#[test]
fn a_stacks_key_changes_only_with_a_setting_that_changes_its_masters() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let times: Vec<i64> = (0..12).map(|i| light_at - 86_400 + i * 60).collect();
    let conn = dark_library(&temp, &times);
    let light = test_light(&temp, light_at);
    let key = || selection_hash(&select_for_light(&conn, &light).unwrap(), false);
    let default = key();
    {
        // Flags and grades rebuild nothing.
        let _rules = RulesInForce::global(&[
            ("thin_master_frames", serde_json::json!(8)),
            ("check_no_flat", serde_json::json!("off")),
            ("flat_check_age_days", serde_json::json!(10)),
        ]);
        assert_eq!(key(), default);
    }
    {
        // A setting at its default value is no change either.
        let _rules = RulesInForce::global(&[("complete_dark_frames", serde_json::json!(10))]);
        assert_eq!(key(), default);
    }
    // The complete night changes which darks the master takes, though
    // not which darks match.
    let _rules = RulesInForce::global(&[("complete_dark_frames", serde_json::json!(20))]);
    assert_ne!(key(), default);
}

#[test]
fn a_dark_masters_key_follows_its_stray_light_limit() {
    let key = |limit: Option<f32>| source_set_hash(&[], None, None, false, limit, None);
    let unscreened = key(None);
    let first_limit = key(Some(LEGACY_DARK_LEVEL_LIMIT));
    assert_ne!(first_limit, unscreened);
    // A wider limit leaves fewer darks out: another master, another key.
    assert_ne!(key(Some(4.0)), first_limit);
    assert_ne!(key(Some(4.0)), key(Some(2.0)));
    assert_eq!(key(Some(4.0)), key(Some(4.0)));
}
