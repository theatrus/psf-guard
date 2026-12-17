import type { FieldSpec } from '../api/types';

/**
 * The tunable calibration checks as `GET /api/settings/calibration` sends
 * them, for component tests. Copied from the server's
 * `calibration::rules::fields`; the server is the authority.
 */
export const CALIBRATION_RULE_FIELDS: FieldSpec[] = [
  {
    "key": "rotation_tolerance_deg",
    "group": "matching",
    "label": "Flat rotation",
    "help": "Maximum difference between the flat and light rotator angles. Flats within one master must still be within 2° of each other.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 0.0,
      "max": 180.0,
      "step": 0.1,
      "unit": "°"
    },
    "default": 2.0
  },
  {
    "key": "focal_length_tolerance_mm",
    "group": "matching",
    "label": "Flat focal length",
    "help": "Maximum difference between the flat and light focal lengths. Flats within one master must still be within 1 mm of each other.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 0.0,
      "max": 100.0,
      "step": 0.1,
      "unit": "mm"
    },
    "default": 1.0
  },
  {
    "key": "dark_temperature_tolerance_c",
    "group": "matching",
    "label": "Dark temperature",
    "help": "Maximum sensor temperature difference between a dark and light, or between a dark flat and flat. Darks within one master must still be within 1 °C of each other.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 0.0,
      "max": 20.0,
      "step": 0.1,
      "unit": "°C"
    },
    "default": 3.0
  },
  {
    "key": "flat_session_hours",
    "group": "matching",
    "label": "Flat session",
    "help": "Maximum time span of flats combined into one master. With measured grouping, PSF Guard combines nights only when their flat measurements match.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 1.0,
      "max": 720.0,
      "step": 1.0,
      "unit": "h"
    },
    "default": 24.0
  },
  {
    "key": "use_darks",
    "group": "matching",
    "label": "Use darks",
    "help": "Turn off to calibrate lights with bias and flats only, without flagging missing darks.",
    "effect": "matching",
    "kind": {
      "type": "toggle"
    },
    "default": true
  },
  {
    "key": "external_masters",
    "group": "matching",
    "label": "External masters",
    "help": "A master from PixInsight, Siril or another tool is matched on what its header kept and used as it is.",
    "effect": "matching",
    "kind": {
      "type": "choice",
      "options": [
        {
          "value": "prefer",
          "label": "Whenever one matches"
        },
        {
          "value": "fallback",
          "label": "Only if raw frames can't build one"
        },
        {
          "value": "ignore",
          "label": "Never"
        }
      ]
    },
    "default": "prefer"
  },
  {
    "key": "allow_flat_gain_offset_mismatch",
    "group": "matching",
    "label": "External flat masters at another gain",
    "help": "Use an external flat master whose gain or offset differs from the light's, when its own flat darks were subtracted (its header records DARKSUB). Turn on only when the camera's normalized flat does not change with gain. Raw flats, darks and bias still match the light's gain and offset.",
    "effect": "matching",
    "kind": {
      "type": "toggle"
    },
    "default": false
  },
  {
    "key": "night_zone",
    "group": "matching",
    "label": "Rig's time zone",
    "help": "Calibration nights end at local noon so dawn flats remain in one session. Automatic uses the site longitude recorded in frame headers, then the clock if no longitude is available. Choose an offset if that information is missing or incorrect.",
    "effect": "grades",
    "kind": {
      "type": "choice",
      "options": [
        {
          "value": "auto",
          "label": "Automatic (from frames)"
        },
        {
          "value": "-12",
          "label": "UTC−12"
        },
        {
          "value": "-11",
          "label": "UTC−11"
        },
        {
          "value": "-10",
          "label": "UTC−10"
        },
        {
          "value": "-9.5",
          "label": "UTC−9:30"
        },
        {
          "value": "-9",
          "label": "UTC−9"
        },
        {
          "value": "-8",
          "label": "UTC−8"
        },
        {
          "value": "-7",
          "label": "UTC−7"
        },
        {
          "value": "-6",
          "label": "UTC−6"
        },
        {
          "value": "-5",
          "label": "UTC−5"
        },
        {
          "value": "-4",
          "label": "UTC−4"
        },
        {
          "value": "-3.5",
          "label": "UTC−3:30"
        },
        {
          "value": "-3",
          "label": "UTC−3"
        },
        {
          "value": "-2",
          "label": "UTC−2"
        },
        {
          "value": "-1",
          "label": "UTC−1"
        },
        {
          "value": "0",
          "label": "UTC"
        },
        {
          "value": "1",
          "label": "UTC+1"
        },
        {
          "value": "2",
          "label": "UTC+2"
        },
        {
          "value": "3",
          "label": "UTC+3"
        },
        {
          "value": "3.5",
          "label": "UTC+3:30"
        },
        {
          "value": "4",
          "label": "UTC+4"
        },
        {
          "value": "4.5",
          "label": "UTC+4:30"
        },
        {
          "value": "5",
          "label": "UTC+5"
        },
        {
          "value": "5.5",
          "label": "UTC+5:30"
        },
        {
          "value": "5.75",
          "label": "UTC+5:45"
        },
        {
          "value": "6",
          "label": "UTC+6"
        },
        {
          "value": "6.5",
          "label": "UTC+6:30"
        },
        {
          "value": "7",
          "label": "UTC+7"
        },
        {
          "value": "8",
          "label": "UTC+8"
        },
        {
          "value": "8.75",
          "label": "UTC+8:45"
        },
        {
          "value": "9",
          "label": "UTC+9"
        },
        {
          "value": "9.5",
          "label": "UTC+9:30"
        },
        {
          "value": "10",
          "label": "UTC+10"
        },
        {
          "value": "10.5",
          "label": "UTC+10:30"
        },
        {
          "value": "11",
          "label": "UTC+11"
        },
        {
          "value": "12",
          "label": "UTC+12"
        },
        {
          "value": "12.75",
          "label": "UTC+12:45"
        },
        {
          "value": "13",
          "label": "UTC+13"
        },
        {
          "value": "14",
          "label": "UTC+14"
        }
      ]
    },
    "default": "auto"
  },
  {
    "key": "dark_reach_days",
    "group": "darks",
    "label": "Maximum time difference for darks",
    "help": "Maximum time between a dark and the light it calibrates. Darks outside this range are excluded unless explicitly assigned to the light.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 1.0,
      "max": 3650.0,
      "step": 1.0,
      "unit": "days"
    },
    "default": 183.0
  },
  {
    "key": "complete_dark_frames",
    "group": "darks",
    "label": "Minimum darks for a single-night master",
    "help": "If the nearest night has this many matching darks, build the master from that night alone. Otherwise, combine nights within the allowed time range.",
    "effect": "matching",
    "kind": {
      "type": "count",
      "min": 2,
      "max": 64,
      "unit": "darks"
    },
    "default": 10
  },
  {
    "key": "dark_choice",
    "group": "darks",
    "label": "Dark selection preference",
    "help": "Choose whether to prefer a complete set of darks over a nearer set with fewer frames. This preference also applies to bias masters and WBPP exports.",
    "effect": "matching",
    "kind": {
      "type": "choice",
      "options": [
        {
          "value": "complete",
          "label": "Complete set first"
        },
        {
          "value": "nearest",
          "label": "Nearest set"
        }
      ]
    },
    "default": "complete"
  },
  {
    "key": "flat_grouping",
    "group": "flat_groups",
    "label": "Group flats",
    "help": "By measurement: combine nights only when their flats match, and use flats from the same side of a measured change as the light. By time only: build one master per flat session.",
    "effect": "matching",
    "kind": {
      "type": "choice",
      "options": [
        {
          "value": "measured",
          "label": "By measurement"
        },
        {
          "value": "time",
          "label": "By time only"
        }
      ]
    },
    "default": "measured"
  },
  {
    "key": "flat_split_dust_pct",
    "group": "flat_groups",
    "label": "Dust split",
    "help": "Maximum dust difference between nights that share a flat master, as a percentage of the sky background.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 0.1,
      "max": 10.0,
      "step": 0.1,
      "unit": "%"
    },
    "default": 1.0
  },
  {
    "key": "flat_split_pattern_pct",
    "group": "flat_groups",
    "label": "Light pattern split",
    "help": "Maximum broad pattern difference between nights that share a flat master, after removing a linear gradient. This includes changes in vignetting.",
    "effect": "matching",
    "kind": {
      "type": "number",
      "min": 0.2,
      "max": 20.0,
      "step": 0.1,
      "unit": "%"
    },
    "default": 2.0
  },
  {
    "key": "flat_max_age_days",
    "group": "checks",
    "label": "Flat age limit",
    "help": "Flag lights as uncalibratable when the time between the light and its matching flats exceeds this limit.",
    "effect": "flags",
    "kind": {
      "type": "number",
      "min": 0.0,
      "max": 3650.0,
      "step": 1.0,
      "unit": "days",
      "zero": "no limit"
    },
    "default": 60.0
  },
  {
    "key": "flat_check_age_days",
    "group": "checks",
    "label": "Flat age warning",
    "help": "Flag lights for review when the time to their matching flats exceeds this warning threshold but remains within the age limit.",
    "effect": "flags",
    "kind": {
      "type": "number",
      "min": 0.0,
      "max": 3650.0,
      "step": 1.0,
      "unit": "days",
      "zero": "off"
    },
    "default": 30.0
  },
  {
    "key": "thin_master_frames",
    "group": "checks",
    "label": "Minimum frames in bias and dark masters",
    "help": "Flag bias or dark masters with fewer source frames than this threshold because they can add read noise.",
    "effect": "flags",
    "kind": {
      "type": "count",
      "min": 2,
      "max": 64,
      "unit": "frames"
    },
    "default": 5
  },
  {
    "key": "check_no_library",
    "group": "checks",
    "label": "No frames for its camera",
    "help": "Nothing in the library matches the light's camera and settings, though the library holds frames for other cameras.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_no_flat",
    "group": "checks",
    "label": "No matching flat",
    "help": "No flat matches the light, though the library holds flats for its camera.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_no_bias_or_dark",
    "group": "checks",
    "label": "No matching bias or dark",
    "help": "Neither a bias nor a dark matches the light, though the library holds one.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_stale_flats",
    "group": "checks",
    "label": "Flats past the age limit",
    "help": "The flats that match were shot further from the light than the flat age limit.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_thin_dark",
    "group": "checks",
    "label": "Dark master has too few frames",
    "help": "The dark master has fewer than the minimum number of frames.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_thin_bias",
    "group": "checks",
    "label": "Bias master has too few frames",
    "help": "The bias master has fewer than the minimum number of frames. Flag the light as Poor if it has no dark master, or Check if it has one.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor",
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_flat_spots",
    "group": "checks",
    "label": "Changing spots in flats",
    "help": "Spots that come and go across its flats, such as drying dew, sit in most of them and so in their master. The flat-grade limits for spots carried into the master decide check or poor.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "poor",
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_old_flats",
    "group": "checks",
    "label": "Old flats",
    "help": "Its flats were shot further away than the 'worth a look' age.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_mixed_flats",
    "group": "checks",
    "label": "Flats from several nights",
    "help": "The master combines nights whose flats have not been compared. Nights with matching flat measurements do not trigger this check.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_flats_differ",
    "group": "checks",
    "label": "Flats from across a change",
    "help": "A measured change, such as new dust, lies between the light and its flats, or the light was shot while it happened and nothing tells which side it is on.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_suspect_frames",
    "group": "checks",
    "label": "Suspect frames in calibration masters",
    "help": "The light's calibration masters include frames graded Suspect.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "check_short_after_keep_out",
    "group": "checks",
    "label": "Too few frames after manual exclusions",
    "help": "Manual exclusions leave the light's masters with fewer than the minimum number of frames.",
    "effect": "flags",
    "kind": {
      "type": "check",
      "levels": [
        "check"
      ]
    },
    "default": "flag"
  },
  {
    "key": "grade_bias_level",
    "group": "grades",
    "label": "Bias level",
    "help": "Difference between a bias frame's level and the level of its comparison set, measured in units of the set's noise.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1000.0,
      "step": 0.1,
      "unit": "σ",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 3.0,
      "suspect": 1.0
    }
  },
  {
    "key": "grade_bias_noise",
    "group": "grades",
    "label": "Bias noise",
    "help": "A bias's noise as a ratio to its set's.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100.0,
      "step": 0.05,
      "unit": "×",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 1.3,
      "suspect": 1.1
    }
  },
  {
    "key": "grade_bias_banding",
    "group": "grades",
    "label": "Bias banding",
    "help": "Row or column banding as a ratio to the frame's own noise.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100.0,
      "step": 0.05,
      "unit": "×",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 0.5,
      "suspect": 0.25
    }
  },
  {
    "key": "grade_dark_level_rise",
    "group": "grades",
    "label": "Dark stray light",
    "help": "How far a dark's level rises above the median level of its matching darks, in units of how much their levels scatter. A rise of fewer than five sample steps (5 ADU in 16-bit data) is never flagged. Light leaks raise this value.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1000.0,
      "step": 0.1,
      "unit": "σ",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 5.0,
      "suspect": 3.0
    }
  },
  {
    "key": "grade_dark_noise",
    "group": "grades",
    "label": "Dark noise",
    "help": "A dark's noise as a ratio to the median of its matching darks, leaving out those with stray light unless more than half have it. Noise that adds less than one sample step (1 ADU in 16-bit data) is never flagged.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100.0,
      "step": 0.05,
      "unit": "×",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 1.3,
      "suspect": 1.1
    }
  },
  {
    "key": "grade_dark_hot_pixels",
    "group": "grades",
    "label": "Dark hot pixels",
    "help": "A dark's hot pixels as a ratio to its peers'.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1000.0,
      "step": 0.1,
      "unit": "×",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 3.0,
      "suspect": 1.5
    }
  },
  {
    "key": "grade_dark_banding",
    "group": "grades",
    "label": "Dark banding",
    "help": "Row or column banding as a ratio to the frame's own noise.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100.0,
      "step": 0.05,
      "unit": "×",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 0.5,
      "suspect": 0.25
    }
  },
  {
    "key": "grade_flat_clipped",
    "group": "grades",
    "label": "Flat clipping",
    "help": "Share of a flat's samples at full scale.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1.0,
      "step": 0.0001,
      "unit": "%",
      "percent": true,
      "lower_is_worse": false
    },
    "default": {
      "poor": 0.005,
      "suspect": 0.0005
    }
  },
  {
    "key": "grade_flat_bright",
    "group": "grades",
    "label": "Flat too bright",
    "help": "The brightest channel's level as a share of full scale.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1.0,
      "step": 0.01,
      "unit": "%",
      "percent": true,
      "lower_is_worse": false
    },
    "default": {
      "poor": 0.92,
      "suspect": 0.8
    }
  },
  {
    "key": "grade_flat_dim",
    "group": "grades",
    "label": "Flat too dim",
    "help": "The dimmest channel's level as a share of full scale; lower is worse.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1.0,
      "step": 0.01,
      "unit": "%",
      "percent": true,
      "lower_is_worse": true
    },
    "default": {
      "poor": 0.03,
      "suspect": 0.1
    }
  },
  {
    "key": "grade_flat_illumination",
    "group": "grades",
    "label": "Flat light pattern",
    "help": "How far a flat's light pattern falls off its session's. Sky flats shot as the sky changes differ more.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 1.0,
      "step": 0.001,
      "unit": "%",
      "percent": true,
      "lower_is_worse": false
    },
    "default": {
      "poor": 0.05,
      "suspect": 0.02
    }
  },
  {
    "key": "grade_flat_spots",
    "group": "grades",
    "label": "Flat spots",
    "help": "Clear spots in one flat.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100000.0,
      "step": 1.0,
      "unit": "spots",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 500.0,
      "suspect": 100.0
    }
  },
  {
    "key": "grade_flat_changing_spots",
    "group": "grades",
    "label": "Flat changing spots",
    "help": "Spots in one flat that change across its session.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100000.0,
      "step": 1.0,
      "unit": "spots",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 20.0,
      "suspect": 3.0
    }
  },
  {
    "key": "grade_flat_carried_spots",
    "group": "grades",
    "label": "Carried flat spots",
    "help": "Changing spots present in most flats in a set can remain in the master. These thresholds determine the grade for the Changing spots in flats check.",
    "effect": "grades",
    "kind": {
      "type": "limits",
      "min": 0.0,
      "max": 100000.0,
      "step": 1.0,
      "unit": "spots",
      "percent": false,
      "lower_is_worse": false
    },
    "default": {
      "poor": 10.0,
      "suspect": 1.0
    }
  }
];
