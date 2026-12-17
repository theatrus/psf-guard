//! The filters a rig's images are taken through, as PSF Guard records them
//! for the rig and writes them into a stack's header, and as a new Studio
//! picture's Color calibration step starts with them.
//!
//! A set is written as the Color calibration step's own setting writes it,
//! such as `chroma` or `chroma_3nm`, so a value needs no translation.

use crate::color::StackColorRole;
use crate::studio::{
    flow_operations as op, set_control, step_controls, Choice, ControlContext, ControlKind,
    Document, StageKind, StepKind,
};
use seiza_fits::{HeaderValue, WriteHeaderCard};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The header card that records the LRGB filters.
pub const LRGB_CARD: &str = "LRGBFILT";
/// The header card that records the narrowband filters.
pub const NARROWBAND_CARD: &str = "NBFILT";

/// The Color calibration step's setting for the LRGB filters.
const LRGB_SETTING: &str = "filters";
/// The Color calibration step's setting for the narrowband filters.
const NARROWBAND_SETTING: &str = "narrowband_filters";

/// The LRGB filters and the narrowband filters, each when it is known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FilterSets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub lrgb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub narrowband: Option<String>,
}

/// The sets a person can choose from, without "none".
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FilterChoices {
    pub lrgb: Vec<Choice>,
    pub narrowband: Vec<Choice>,
}

/// The sets a person can choose from: those the Color calibration step
/// offers.
pub fn filter_choices() -> FilterChoices {
    FilterChoices {
        lrgb: choices_of(LRGB_SETTING),
        narrowband: choices_of(NARROWBAND_SETTING),
    }
}

fn choices_of(setting: &str) -> Vec<Choice> {
    step_controls(op::COLOR_CALIBRATION)
        .list()
        .into_iter()
        .find(|control| control.path == setting)
        .map(|control| match control.kind {
            ControlKind::Choice { choices } => choices,
            _ => Vec::new(),
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|choice| choice.value != "none")
        .collect()
}

/// `value` when `setting` offers it. A set this build does not know, such
/// as one a newer PSF Guard wrote, is left out.
fn offered(setting: &str, value: &str) -> Option<String> {
    let value = value.trim();
    choices_of(setting)
        .into_iter()
        .find(|choice| choice.value.eq_ignore_ascii_case(value))
        .map(|choice| choice.value)
}

impl FilterSets {
    pub fn is_empty(&self) -> bool {
        self.lrgb.is_none() && self.narrowband.is_none()
    }

    /// The sets that this build offers.
    pub fn known(&self) -> Self {
        let keep = |setting: &str, value: &Option<String>| {
            offered(setting, value.as_deref().unwrap_or(""))
        };
        Self {
            lrgb: keep(LRGB_SETTING, &self.lrgb),
            narrowband: keep(NARROWBAND_SETTING, &self.narrowband),
        }
    }

    /// These sets, with those `other` knows where these do not.
    pub fn or(self, other: Self) -> Self {
        Self {
            lrgb: self.lrgb.or(other.lrgb),
            narrowband: self.narrowband.or(other.narrowband),
        }
    }

    /// The cards that record the sets in a stack's header.
    pub fn header_cards(&self) -> Vec<WriteHeaderCard> {
        [
            (LRGB_CARD, &self.lrgb, "LRGB filters"),
            (NARROWBAND_CARD, &self.narrowband, "narrowband filters"),
        ]
        .into_iter()
        .filter_map(|(card, value, comment)| {
            Some(
                WriteHeaderCard::new(card, HeaderValue::String(value.clone()?))
                    .with_comment(comment),
            )
        })
        .collect()
    }

    /// The sets a stack's header records.
    pub fn in_header(headers: &[(String, HeaderValue)]) -> Self {
        let text = |card: &str| crate::image_io::header_text(headers, card).map(str::to_string);
        Self {
            lrgb: text(LRGB_CARD),
            narrowband: text(NARROWBAND_CARD),
        }
        .known()
    }

    /// The sets a picture's stack files record: the LRGB filters from a
    /// luminance, red, green or blue stack, and the narrowband filters from
    /// a stack of a line. A file that cannot be read records none.
    pub fn of_stacks<'a>(stacks: impl IntoIterator<Item = (StackColorRole, &'a Path)>) -> Self {
        let mut found = Self::default();
        for (role, path) in stacks {
            let line = is_line(role);
            if (line && found.narrowband.is_some()) || (!line && found.lrgb.is_some()) {
                continue;
            }
            let Ok(header) = seiza_image_io::read_header(path) else {
                continue;
            };
            let sets = Self::in_header(&header.cards);
            if line {
                found.narrowband = sets.narrowband;
            } else {
                found.lrgb = sets.lrgb;
            }
        }
        found
    }

    /// Starts `document`'s Color calibration step with these sets. A
    /// setting a person chose is kept, "None" included, and a picture with
    /// no narrowband line is not given narrowband filters, nor one with
    /// lines alone LRGB filters. Returns whether the document changed.
    pub fn start(&self, document: &mut Document) -> bool {
        let sets = self.known();
        let channels = document.channels();
        let has = |line: bool| {
            [
                StackColorRole::Luminance,
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
                StackColorRole::Ha,
                StackColorRole::Oiii,
                StackColorRole::Sii,
            ]
            .into_iter()
            .filter(|role| is_line(*role) == line)
            .any(|role| channels.iter().any(|channel| channel == role.input_name()))
        };
        let wanted = [
            (LRGB_SETTING, sets.lrgb.filter(|_| has(false))),
            (NARROWBAND_SETTING, sets.narrowband.filter(|_| has(true))),
        ];
        let Some((id, mut settings)) = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::COLOR_CALIBRATION)
            .and_then(|step| match &step.kind {
                StepKind::Operation { settings, .. } => Some((step.id, settings.clone())),
                _ => None,
            })
        else {
            return false;
        };
        let mut changed = false;
        for (setting, value) in wanted {
            let Some(value) = value.filter(|_| settings[setting].is_null()) else {
                continue;
            };
            let set = set_control(
                op::COLOR_CALIBRATION,
                &settings,
                setting,
                &value.into(),
                &ControlContext::default(),
            );
            if let Ok(new) = set {
                settings = new;
                changed = true;
            }
        }
        changed && document.set_step_settings(id, settings)
    }
}

/// Whether `role` is a narrowband line.
pub fn is_line(role: StackColorRole) -> bool {
    matches!(
        role,
        StackColorRole::Ha | StackColorRole::Oiii | StackColorRole::Sii
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets(lrgb: Option<&str>, narrowband: Option<&str>) -> FilterSets {
        FilterSets {
            lrgb: lrgb.map(str::to_string),
            narrowband: narrowband.map(str::to_string),
        }
    }

    fn picture(roles: &[StackColorRole]) -> Document {
        crate::prepare::new_document("M 42", roles).unwrap()
    }

    const RGB: [StackColorRole; 3] = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];

    /// What the document's Color calibration step has for `setting`.
    fn setting(document: &Document, name: &str) -> serde_json::Value {
        document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find_map(|step| match &step.kind {
                StepKind::Operation { settings, .. }
                    if step.kind.name() == op::COLOR_CALIBRATION =>
                {
                    Some(settings[name].clone())
                }
                _ => None,
            })
            .expect("a Color calibration step")
    }

    #[test]
    fn the_choices_are_those_the_step_offers_without_none() {
        let choices = filter_choices();
        assert!(choices.lrgb.iter().any(|choice| choice.value == "chroma"));
        assert!(choices
            .narrowband
            .iter()
            .any(|choice| choice.value == "antlia_3nm_pro"));
        assert!(choices
            .lrgb
            .iter()
            .chain(&choices.narrowband)
            .all(|choice| choice.value != "none" && !choice.label.is_empty()));
    }

    /// Every choice fits its card, and is read back as it was written.
    #[test]
    fn a_stack_s_header_records_each_set() {
        let choices = filter_choices();
        for lrgb in &choices.lrgb {
            for narrowband in &choices.narrowband {
                let written = sets(Some(&lrgb.value), Some(&narrowband.value));
                let folder = tempfile::tempdir().unwrap();
                let path = folder.path().join("stack.fits");
                seiza_fits::write_f32_image(
                    &path,
                    2,
                    1,
                    seiza_fits::F32ImageData::Mono(&[0.0, 1.0]),
                    &written.header_cards(),
                )
                .unwrap();
                let header = seiza_image_io::read_header(&path).unwrap();
                assert_eq!(FilterSets::in_header(&header.cards), written);
                // A line's stack gives the narrowband filters, and a
                // color's the LRGB filters.
                assert_eq!(
                    FilterSets::of_stacks([(StackColorRole::Ha, path.as_path())]),
                    sets(None, Some(&narrowband.value))
                );
                assert_eq!(
                    FilterSets::of_stacks([(StackColorRole::Red, path.as_path())]),
                    sets(Some(&lrgb.value), None)
                );
            }
        }
        assert!(FilterSets::default().header_cards().is_empty());
    }

    #[test]
    fn a_set_this_build_does_not_offer_is_left_out() {
        assert_eq!(
            sets(Some("chroma_2031"), Some("none")).known(),
            FilterSets::default()
        );
        assert_eq!(
            FilterSets::of_stacks([(StackColorRole::Red, Path::new("/no/such/stack.fits"))]),
            FilterSets::default()
        );
    }

    #[test]
    fn a_new_picture_starts_with_the_filters_of_its_stacks() {
        let known = sets(Some("chroma"), Some("chroma_3nm"));
        let mut rgb = picture(&RGB);
        assert!(known.start(&mut rgb));
        assert_eq!(setting(&rgb, "filters"), "chroma");
        // No line is there to calibrate.
        assert!(setting(&rgb, "narrowband_filters").is_null());

        let mut lines = picture(&[StackColorRole::Ha, StackColorRole::Oiii]);
        assert!(known.start(&mut lines));
        assert_eq!(setting(&lines, "narrowband_filters"), "chroma_3nm");
        assert!(setting(&lines, "filters").is_null());

        let mut both = picture(&[RGB.as_slice(), &[StackColorRole::Ha]].concat());
        assert!(known.start(&mut both));
        assert_eq!(setting(&both, "filters"), "chroma");
        assert_eq!(setting(&both, "narrowband_filters"), "chroma_3nm");
    }

    #[test]
    fn a_picture_keeps_the_filters_a_person_chose() {
        let mut document = picture(&RGB);
        assert!(!FilterSets::default().start(&mut document));
        assert!(sets(Some("antlia"), None).start(&mut document));
        assert!(!sets(Some("chroma"), None).start(&mut document));
        assert_eq!(setting(&document, "filters"), "antlia");
    }
}
