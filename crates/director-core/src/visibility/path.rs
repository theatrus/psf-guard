//! Motion of a validated program target relative to the fixed-star model.
use super::IcrsPosition;
use crate::{program::Target, windows::Interval};

pub(crate) trait SkyPath: Copy {
    fn at(self, ms: u64) -> IcrsPosition;
    fn motion_radius(self, span: Interval) -> f64;
}

impl SkyPath for IcrsPosition {
    fn at(self, _: u64) -> IcrsPosition {
        self
    }
    fn motion_radius(self, _: Interval) -> f64 {
        0.0
    }
}

impl SkyPath for &Target {
    fn at(self, ms: u64) -> IcrsPosition {
        self.position_at(ms)
    }

    fn motion_radius(self, span: Interval) -> f64 {
        let Some(track) = &self.track else { return 0.0 };
        let mid = span.start_ms + (span.end_ms - span.start_ms) / 2;
        // Bound the path length from the midpoint in either direction, including
        // reversals between samples. Outside the track position_at holds still.
        let first = track
            .partition_point(|p| p.at_ms <= span.start_ms)
            .saturating_sub(1);
        let mut before = 0.0_f64;
        let mut after = 0.0_f64;
        for pair in track[first..].windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.at_ms >= span.end_ms {
                break;
            }
            let (from, to) = (a.position(), b.position());
            let ra = ((to.ra_degrees - from.ra_degrees + 180.0).rem_euclid(360.0) - 180.0).abs();
            let dec = (to.dec_degrees - from.dec_degrees).abs();
            // Linear interpolation in RA and Dec. The spherical metric scales
            // RA by cos(Dec), largest at the point nearest the equator.
            let nearest = 0.0_f64.clamp(
                from.dec_degrees.min(to.dec_degrees),
                from.dec_degrees.max(to.dec_degrees),
            );
            let rate = (ra * nearest.to_radians().cos()).hypot(dec) / (b.at_ms - a.at_ms) as f64;
            let overlap =
                |start: u64, end: u64| end.min(b.at_ms).saturating_sub(start.max(a.at_ms)) as f64;
            before += rate * overlap(span.start_ms, mid);
            after += rate * overlap(mid, span.end_ms);
        }
        before.max(after)
    }
}
