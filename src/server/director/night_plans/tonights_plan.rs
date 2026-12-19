//! The plan for tonight, as a night alert: before dusk at a rig's site, one
//! message with what the rig is planned to shoot. See `docs/ALERTS.md`.
//!
//! A timer looks every few minutes while the alert is on. It reads each
//! rig's dusk from the night plans, and schedules the night only for the
//! rigs whose dusk is near. Nothing is written but a small memory of the
//! nights already sent, in each rig database's cache folder.

use super::*;
use crate::alert_message::{self, Alert, AlertKey};
use crate::alert_settings::{self, AlertSettings};
use crate::server::director::Host;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// How often the timer looks.
pub(in crate::server::director) const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
/// The longest the timer goes without reading every rig's dusk again, so a
/// rig added or moved is noticed.
const READ_DUSKS_EVERY_MS: u64 = 60 * 60_000;
/// The file that keeps the nights already sent, in the rig database's cache
/// folder.
const MEMORY_FILE: &str = "alerts-tonights-plan.json";
/// The most targets a title lists.
const TITLE_TARGETS: usize = 3;
/// The most blocks a message lists, so it stays inside a chat's limit.
const MESSAGE_BLOCKS: usize = 12;

/// When the timer next reads the rigs' dusks, and the lead that instant was
/// worked out for.
#[derive(Default)]
pub(in crate::server::director) struct Due(Mutex<Option<(u64, u32)>>);

impl Due {
    /// Whether nothing can be due at `now_ms` with this lead.
    fn waits(&self, now_ms: u64, minutes: u32) -> bool {
        self.0
            .lock()
            .is_ok_and(|due| due.is_some_and(|(at_ms, lead)| lead == minutes && now_ms < at_ms))
    }

    fn set(&self, at_ms: u64, minutes: u32) {
        if let Ok(mut due) = self.0.lock() {
            *due = Some((at_ms, minutes));
        }
    }

    #[cfg(test)]
    pub(in crate::server::director) fn clear_for_test(&self) {
        *self.0.lock().unwrap() = None;
    }
}

/// The nights already sent for the rigs of one database.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Memory {
    /// The last night sent, or passed over because the rig owes nothing,
    /// by rig.
    #[serde(default)]
    sent: BTreeMap<Uuid, NightDate>,
}

impl Memory {
    fn load(path: &FilePath) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &FilePath) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = alert_message::partial_path(path);
        std::fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&temporary, path)
    }
}

fn memory_path<S: Host>(state: &S, catalog_slug: &str) -> Option<PathBuf> {
    Some(
        state
            .get_database(catalog_slug)?
            .cache_dir_path()
            .join(MEMORY_FILE),
    )
}

/// Where a rig's night stands at `now_ms`, for a message sent `lead_ms`
/// before dusk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Before the message is due: look again at this instant.
    Later(u64),
    /// Between the lead and dusk: send.
    Due,
    /// Dusk has passed, or the night has none.
    Past,
}

fn standing(dusk_ms: Option<u64>, now_ms: u64, lead_ms: u64) -> Standing {
    match dusk_ms {
        Some(dusk) if now_ms >= dusk => Standing::Past,
        Some(dusk) if now_ms + lead_ms >= dusk => Standing::Due,
        Some(dusk) => Standing::Later(dusk - lead_ms),
        None => Standing::Past,
    }
}

/// One look: send the plan for tonight for each rig whose dusk is near.
pub(in crate::server::director) async fn look<S: Host>(state: Arc<S>) {
    look_with(&state, &alert_settings::current()).await;
}

/// One look with these alerts settings.
pub(in crate::server::director) async fn look_with<S: Host>(
    state: &Arc<S>,
    settings: &AlertSettings,
) {
    if !settings.sends_tonights_plan() {
        return;
    }
    let Ok(service) = enabled(state) else {
        return;
    };
    let minutes = settings.tonights_plan.minutes_before_dusk;
    let lead_ms = u64::from(minutes) * 60_000;
    let now = now_ms();
    if service.tonights_plan.waits(now, minutes) {
        return;
    }
    let summary = Request {
        nights: Some(1),
        moon_altitudes: Some(false),
        ..Request::default()
    };
    let kept = match service
        .night_plans
        .plan_unattended(state, &service, summary)
        .await
    {
        Ok(kept) => kept,
        Err(error) => {
            tracing::debug!(error = ?error, "Tonight's plan: the rigs' dusks could not be read");
            return;
        }
    };
    let mut next = now + READ_DUSKS_EVERY_MS;
    let mut due = Vec::new();
    for rig in &kept.view.rigs {
        let Some(night) = rig.nights.first() else {
            continue;
        };
        match standing(night.dusk_ms, now, lead_ms) {
            Standing::Later(at_ms) => next = next.min(at_ms),
            Standing::Due => {
                let sent = memory_path(state, &rig.catalog_slug)
                    .map(|path| Memory::load(&path))
                    .is_some_and(|memory| memory.sent.get(&rig.rig.id) == Some(&night.date));
                if !sent {
                    due.push(rig.rig.id);
                }
            }
            Standing::Past => {}
        }
    }
    if due.is_empty() {
        service.tonights_plan.set(next, minutes);
        return;
    }
    let scheduled = Request {
        rigs: Some(due),
        nights: Some(1),
        schedule_nights: Some(1),
        moon_altitudes: Some(false),
        ..Request::default()
    };
    let kept = match service
        .night_plans
        .plan_unattended(state, &service, scheduled)
        .await
    {
        Ok(kept) => kept,
        Err(error) => {
            tracing::debug!(error = ?error, "Tonight's plan: the night could not be scheduled");
            return;
        }
    };
    let mut undelivered = false;
    for rig in &kept.view.rigs {
        let Some(tonight) = Tonight::of(rig) else {
            tracing::debug!(rig = %rig.rig.name, "Tonight's plan: the rig has no schedule");
            continue;
        };
        // A rig that owes nothing sends nothing, and is not looked at again
        // tonight.
        if tonight.blocks.is_empty() && !tonight.owes_frames {
            remember(state, rig, tonight.date);
            continue;
        }
        let alert = tonight.alert(settings, now);
        let deliveries = state.send_alert(settings, &alert).await;
        for delivery in deliveries.iter().filter(|delivery| !delivery.sent) {
            tracing::warn!(
                rig = %tonight.rig,
                destination = %delivery.destination,
                error = %delivery.error.as_deref().unwrap_or("not sent"),
                "Tonight's plan was not delivered"
            );
        }
        let sent = deliveries.iter().filter(|delivery| delivery.sent).count();
        if sent == 0 {
            // No destination took it: the next look tries again, until dusk.
            undelivered = true;
            continue;
        }
        tracing::info!(
            rig = %tonight.rig,
            "Tonight's plan sent to {sent} of {} destinations",
            deliveries.len()
        );
        remember(state, rig, tonight.date);
    }
    service
        .tonights_plan
        .set(if undelivered { now } else { next }, minutes);
}

fn remember<S: Host>(state: &S, rig: &RigNights, date: NightDate) {
    let Some(path) = memory_path(state, &rig.catalog_slug) else {
        return;
    };
    let mut memory = Memory::load(&path);
    memory.sent.insert(rig.rig.id, date);
    if let Err(error) = memory.save(&path) {
        tracing::warn!(rig = %rig.rig.name, %error, "Tonight's plan memory was not saved");
    }
}

/// What one rig's message is written from.
#[derive(Debug, Clone, PartialEq)]
struct Tonight {
    rig: String,
    rig_id: Uuid,
    catalog_name: String,
    profile_id: Option<String>,
    date: NightDate,
    /// The site's IANA time zone; without one, times are in UTC.
    time_zone: Option<String>,
    dusk_ms: Option<u64>,
    dawn_ms: Option<u64>,
    dark_hours: f64,
    /// Dark hours the night's availability marks leave.
    available_dark_hours: f64,
    /// The Moon's lit fraction, 0 to 1.
    moon_illumination: f64,
    blocks: Vec<PlannedBlock>,
    frames: u32,
    exposure_hours: f64,
    /// Why the planner could not plan the night.
    note: Option<String>,
    /// Whether any of the rig's plans still owes frames.
    owes_frames: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct PlannedBlock {
    target: String,
    start_ms: u64,
    end_ms: u64,
    /// Each filter's frames and exposure seconds, in the order shot.
    runs: Vec<(String, u32, f64)>,
}

impl Tonight {
    /// A rig's first night with its schedule, or `None` when the night was
    /// not scheduled.
    fn of(rig: &RigNights) -> Option<Self> {
        let night = rig.nights.first()?;
        let scheduled = rig.schedule.as_ref()?.nights.first()?;
        let blocks = scheduled
            .schedule
            .blocks
            .iter()
            .map(|block| {
                let mut runs: Vec<(String, u32, f64)> = Vec::new();
                for run in &block.runs {
                    match runs.iter_mut().find(|(filter, _, seconds)| {
                        *filter == run.filter && *seconds == run.exposure_seconds
                    }) {
                        Some(same) => same.1 += run.frames,
                        None => runs.push((run.filter.clone(), run.frames, run.exposure_seconds)),
                    }
                }
                PlannedBlock {
                    target: block.target.target_name.clone(),
                    start_ms: block.start_ms,
                    end_ms: block.end_ms,
                    runs,
                }
            })
            .collect();
        Some(Self {
            rig: rig.rig.name.clone(),
            rig_id: rig.rig.id,
            catalog_name: rig.catalog_name.clone(),
            profile_id: rig.profile_id.clone(),
            date: night.date,
            time_zone: rig.time_zone.clone(),
            dusk_ms: night.dusk_ms,
            dawn_ms: night.dawn_ms,
            dark_hours: night.dark_hours,
            available_dark_hours: night.available_dark_hours,
            moon_illumination: night.moon_illumination,
            blocks,
            frames: scheduled.schedule.frames,
            exposure_hours: scheduled.schedule.exposure_hours,
            note: scheduled.schedule.note.clone(),
            owes_frames: rig
                .plans
                .iter()
                .flat_map(|plan| &plan.targets)
                .any(|target| target.frames_owed > 0),
        })
    }

    fn alert(&self, settings: &AlertSettings, now_ms: u64) -> Alert {
        Alert {
            key: AlertKey::TonightsPlan,
            profile_id: self.profile_id.clone(),
            preview: None,
            event: "tonights_plan",
            title: self.title(),
            message: self.message(now_ms),
            database: self.catalog_name.clone(),
            target: None,
            filter: None,
            // The rig's night on Rigs › Nights.
            link: settings.server_address.as_deref().map(|address| {
                format!(
                    "{address}/#/rigs?rigsTab=nights&nightRig={}&night={}",
                    self.rig_id, self.date
                )
            }),
            at: alert_message::rfc3339((now_ms / 1000) as i64),
        }
    }

    fn title(&self) -> String {
        let mut targets: Vec<&str> = Vec::new();
        for block in &self.blocks {
            if !targets.contains(&block.target.as_str()) {
                targets.push(&block.target);
            }
        }
        if targets.is_empty() {
            return format!("Tonight on {}: nothing planned", self.rig);
        }
        let more = targets.len().saturating_sub(TITLE_TARGETS);
        let mut listed = targets
            .iter()
            .take(TITLE_TARGETS)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if more > 0 {
            listed.push_str(&format!(" and {more} more"));
        }
        format!("Tonight on {}: {listed}", self.rig)
    }

    fn message(&self, now_ms: u64) -> String {
        let clock = Clock::of(self.time_zone.as_deref());
        let mut lines = Vec::new();
        if let (Some(dusk), Some(dawn)) = (self.dusk_ms, self.dawn_ms) {
            lines.push(format!(
                "Dark from {} to {} {} ({}). Moon {:.0}% lit.",
                clock.time(dusk),
                clock.time(dawn),
                clock.zone(dusk),
                hours(self.dark_hours),
                self.moon_illumination * 100.0
            ));
        }
        for block in self.blocks.iter().take(MESSAGE_BLOCKS) {
            let runs = block
                .runs
                .iter()
                .map(|(filter, frames, seconds)| {
                    let seconds = format!("{seconds:.1}");
                    let seconds = seconds.trim_end_matches('0').trim_end_matches('.');
                    if filter.is_empty() {
                        format!("{frames} × {seconds} s")
                    } else {
                        format!("{filter} {frames} × {seconds} s")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "{}–{} {}: {runs}",
                clock.time(block.start_ms),
                clock.time(block.end_ms),
                block.target
            ));
        }
        if self.blocks.len() > MESSAGE_BLOCKS {
            lines.push(format!("…and {} more.", self.blocks.len() - MESSAGE_BLOCKS));
        }
        if self.blocks.is_empty() {
            lines.push(match &self.note {
                Some(note) => format!("No frames are planned. {note}"),
                None if self.dark_hours > 0.0 && self.available_dark_hours <= 0.0 => {
                    "No frames are planned: the night is marked unavailable.".to_owned()
                }
                None => "No frames are planned: no target that owes frames is inside \
                         the rig's limits tonight."
                    .to_owned(),
            });
        } else {
            lines.push(format!(
                "{} frames, {} of exposure.",
                self.frames,
                hours(self.exposure_hours)
            ));
        }
        lines.push(format!(
            "Planned at {}. Weather, new frames or a changed plan can change the night.",
            clock.time(now_ms)
        ));
        lines.join("\n")
    }
}

/// Hours as `8h 15m`.
fn hours(hours: f64) -> String {
    let minutes = (hours.max(0.0) * 60.0).round() as u64;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// Wall-clock times at a site.
struct Clock(Option<jiff::tz::TimeZone>);

impl Clock {
    /// The clock of an IANA time zone. A zone that is absent or unknown
    /// leaves the clock on UTC.
    fn of(time_zone: Option<&str>) -> Self {
        Self(time_zone.and_then(|name| jiff::tz::TimeZone::get(name).ok()))
    }

    fn zoned(&self, at_ms: u64) -> jiff::ZonedDateTime {
        jiff::Timestamp::from_millisecond(at_ms as i64)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned_datetime(self.0.clone().unwrap_or(jiff::tz::TimeZone::UTC))
    }

    /// `21:40`.
    fn time(&self, at_ms: u64) -> String {
        self.zoned(at_ms).strftime("%H:%M").to_string()
    }

    /// The zone's abbreviation at that instant, such as `PST`.
    fn zone(&self, at_ms: u64) -> String {
        self.zoned(at_ms).strftime("%Z").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    /// 2026-12-07 02:00 UTC: 18:00 on 6 December in Los Angeles.
    const DUSK: u64 = 1_796_608_800_000;

    fn tonight() -> Tonight {
        Tonight {
            rig: "Ridge 130".into(),
            rig_id: Uuid::nil(),
            catalog_name: "Ridge".into(),
            profile_id: Some("6f3a2b1c-0d4e-4f5a-8b9c-1d2e3f4a5b6c".into()),
            date: "2026-12-06".to_owned().try_into().unwrap(),
            time_zone: Some("America/Los_Angeles".into()),
            dusk_ms: Some(DUSK),
            dawn_ms: Some(DUSK + 11 * HOUR + 30 * 60_000),
            dark_hours: 11.5,
            available_dark_hours: 11.5,
            moon_illumination: 0.43,
            blocks: vec![
                PlannedBlock {
                    target: "M31".into(),
                    start_ms: DUSK + 10 * 60_000,
                    end_ms: DUSK + 4 * HOUR,
                    runs: vec![("Ha".into(), 24, 300.0), ("OIII".into(), 12, 300.0)],
                },
                PlannedBlock {
                    target: "NGC 2244".into(),
                    start_ms: DUSK + 4 * HOUR,
                    end_ms: DUSK + 9 * HOUR,
                    runs: vec![("L".into(), 90, 120.5)],
                },
            ],
            frames: 126,
            exposure_hours: 6.0125,
            note: None,
            owes_frames: true,
        }
    }

    #[test]
    fn a_message_is_due_from_the_lead_until_dusk() {
        let lead = HOUR;
        assert_eq!(
            standing(Some(DUSK), DUSK - 2 * HOUR, lead),
            Standing::Later(DUSK - HOUR)
        );
        assert_eq!(standing(Some(DUSK), DUSK - HOUR, lead), Standing::Due);
        assert_eq!(standing(Some(DUSK), DUSK - 1, lead), Standing::Due);
        assert_eq!(standing(Some(DUSK), DUSK, lead), Standing::Past);
        // A night with no dark, as at a high latitude in summer.
        assert_eq!(standing(None, DUSK, lead), Standing::Past);
        // No lead: nothing is due before dusk, so nothing is sent.
        assert_eq!(standing(Some(DUSK), DUSK - 1, 0), Standing::Later(DUSK));
    }

    #[test]
    fn the_message_lists_each_block_in_the_sites_time() {
        let tonight = tonight();
        assert_eq!(tonight.title(), "Tonight on Ridge 130: M31, NGC 2244");
        assert_eq!(
            tonight.message(DUSK - HOUR),
            "Dark from 18:00 to 05:30 PST (11h 30m). Moon 43% lit.\n\
             18:10–22:00 M31: Ha 24 × 300 s, OIII 12 × 300 s\n\
             22:00–03:00 NGC 2244: L 90 × 120.5 s\n\
             126 frames, 6h 1m of exposure.\n\
             Planned at 17:00. Weather, new frames or a changed plan can change the night."
        );
    }

    #[test]
    fn a_site_without_a_time_zone_gets_utc_times() {
        let mut tonight = tonight();
        tonight.time_zone = None;
        let message = tonight.message(DUSK - HOUR);
        assert!(
            message.starts_with("Dark from 02:00 to 13:30 UTC (11h 30m)."),
            "{message}"
        );
        tonight.time_zone = Some("Not/A_Zone".into());
        assert!(tonight.message(DUSK).contains("to 13:30 UTC"));
    }

    #[test]
    fn a_night_with_nothing_planned_explains_why() {
        let mut tonight = tonight();
        tonight.blocks.clear();
        assert_eq!(tonight.title(), "Tonight on Ridge 130: nothing planned");
        assert!(tonight
            .message(DUSK)
            .contains("No frames are planned: no target that owes frames is inside"));
        tonight.available_dark_hours = 0.0;
        assert!(tonight
            .message(DUSK)
            .contains("No frames are planned: the night is marked unavailable."));
        tonight.note = Some("The Sun does not set.".into());
        assert!(tonight
            .message(DUSK)
            .contains("No frames are planned. The Sun does not set."));
    }

    #[test]
    fn a_long_night_names_three_targets_in_its_title() {
        let mut tonight = tonight();
        let block = tonight.blocks[0].clone();
        for target in ["IC 1805", "M33", "M31"] {
            tonight.blocks.push(PlannedBlock {
                target: target.into(),
                ..block.clone()
            });
        }
        assert_eq!(
            tonight.title(),
            "Tonight on Ridge 130: M31, NGC 2244, IC 1805 and 1 more"
        );
    }

    #[test]
    fn a_message_lists_at_most_twelve_blocks() {
        let mut tonight = tonight();
        let block = tonight.blocks[0].clone();
        tonight.blocks = vec![block; 15];
        let message = tonight.message(DUSK);
        assert_eq!(message.matches("M31: Ha").count(), 12, "{message}");
        assert!(message.contains("\n…and 3 more.\n"), "{message}");
        assert!(message.chars().count() < 2000);
    }

    #[test]
    fn the_alert_goes_to_the_rigs_profile_and_links_to_its_night() {
        let settings = AlertSettings {
            server_address: Some("https://guard.example.net".into()),
            ..AlertSettings::default()
        };
        let alert = tonight().alert(&settings, DUSK - HOUR);
        assert_eq!(alert.event, "tonights_plan");
        assert_eq!(alert.database, "Ridge");
        assert_eq!(
            alert.profile_id.as_deref(),
            Some("6f3a2b1c-0d4e-4f5a-8b9c-1d2e3f4a5b6c")
        );
        assert_eq!(
            alert.link.as_deref(),
            Some(
                "https://guard.example.net/#/rigs?rigsTab=nights\
                 &nightRig=00000000-0000-0000-0000-000000000000&night=2026-12-06"
            )
        );
        assert_eq!(alert.at, "2026-12-07T01:00:00Z");
    }

    #[test]
    fn the_memory_keeps_the_last_night_sent_for_each_rig() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(MEMORY_FILE);
        assert_eq!(Memory::load(&path), Memory::default());
        let rig = Uuid::new_v4();
        let mut memory = Memory::default();
        memory.sent.insert(rig, tonight().date);
        memory.save(&path).unwrap();
        assert_eq!(Memory::load(&path).sent.get(&rig), Some(&tonight().date));
    }

    #[test]
    fn the_timer_waits_until_the_next_message_is_due() {
        let due = Due::default();
        assert!(!due.waits(DUSK, 60));
        due.set(DUSK, 60);
        assert!(due.waits(DUSK - 1, 60));
        assert!(!due.waits(DUSK, 60));
        // A changed lead reads the dusks again.
        assert!(!due.waits(DUSK - 1, 30));
    }
}
