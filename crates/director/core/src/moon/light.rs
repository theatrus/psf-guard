//! How bright moonlight makes the sky at a target, and what that costs in
//! exposure time.
//!
//! The brightness follows Krisciunas and Schaefer (1991),
//! doi:10.1086/132921, in the V band with their extinction. It is a model of
//! a clear sky: a prediction to plan with, never evidence about a frame.
//! What a rig's filter makes of that light is measured from its own frames;
//! see [`super::response`].

use crate::ephemeris::{moon_at_site, separation_degrees, sun_position};
use crate::night::planning_orientation;
use crate::visibility::{IcrsPosition, Observer, Site};
use serde::{Deserialize, Serialize};

/// V-band extinction in magnitudes per airmass.
const EXTINCTION: f64 = 0.172;
/// The dark sky's brightness at the zenith, in nanolamberts: V of about 21.6
/// per square arcsecond. Moonlight is counted in this unit.
const DARK_ZENITH_NANOLAMBERTS: f64 = 79.0;
/// The model is not fitted to the sky lower than this.
pub const LOWEST_TARGET_DEGREES: f64 = 20.0;
/// Nor closer to the Moon than this.
pub const CLOSEST_MOON_DEGREES: f64 = 10.0;

/// Where the Moon and a target stand at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoonlitSky {
    /// The Sun-Moon-Earth angle: 0 at full Moon, 180 at new Moon.
    pub phase_angle_degrees: f64,
    pub separation_degrees: f64,
    pub moon_altitude_degrees: f64,
    pub target_altitude_degrees: f64,
}

/// Airmass through the layer that scatters moonlight.
fn airmass(altitude_degrees: f64) -> f64 {
    let sin_zenith = (90.0 - altitude_degrees).to_radians().sin();
    (1.0 - 0.96 * sin_zenith * sin_zenith).powf(-0.5)
}

fn dimmed(airmass: f64) -> f64 {
    10f64.powf(-0.4 * EXTINCTION * airmass)
}

impl MoonlitSky {
    /// The sky over `target` from `site`, or `None` when the ephemeris does
    /// not cover the instant.
    pub fn at(site: Site, target: IcrsPosition, unix_ms: u64) -> Option<Self> {
        SkyInstant::at(site, unix_ms)?.over(target)
    }

    /// Whether the model covers this sky.
    fn covered(&self) -> bool {
        (LOWEST_TARGET_DEGREES..=90.0).contains(&self.target_altitude_degrees)
            && (0.0..=180.0).contains(&self.phase_angle_degrees)
            && (0.0..=180.0).contains(&self.separation_degrees)
            && (-90.0..=90.0).contains(&self.moon_altitude_degrees)
            && (self.moon_altitude_degrees <= 0.0
                || self.separation_degrees >= CLOSEST_MOON_DEGREES)
    }

    /// Moonlight at the target, in dark zenith skies: 1 doubles the
    /// brightness of a dark sky overhead. Zero while the Moon is down;
    /// `None` outside the model's range.
    pub fn moonlight(&self) -> Option<f64> {
        if !self.covered() {
            return None;
        }
        if self.moon_altitude_degrees <= 0.0 {
            return Some(0.0);
        }
        let phase = self.phase_angle_degrees;
        let moon = 10f64.powf(-0.4 * (3.84 + 0.026 * phase + 4e-9 * phase.powi(4)));
        let separation = self.separation_degrees;
        let scattered = 10f64.powf(5.36) * (1.06 + separation.to_radians().cos().powi(2))
            + 10f64.powf(6.15 - separation / 40.0);
        let brightness = scattered
            * moon
            * dimmed(airmass(self.moon_altitude_degrees))
            * (1.0 - dimmed(airmass(self.target_altitude_degrees)));
        Some(brightness / DARK_ZENITH_NANOLAMBERTS)
    }

    /// The brightness of the moonless sky at the target's altitude, in dark
    /// zenith skies. `None` outside the model's range.
    pub fn dark_sky(&self) -> Option<f64> {
        self.covered().then(|| {
            let airmass = airmass(self.target_altitude_degrees);
            dimmed(airmass - 1.0) * airmass
        })
    }
}

/// A measured sky share below this is too close to none to scale by.
const LEAST_SKY_SHARE: f64 = 0.1;

/// The Moon over one site at one instant, for any number of targets.
#[derive(Clone, Copy)]
pub struct SkyInstant {
    observer: Observer,
    moon: IcrsPosition,
    phase_angle_degrees: f64,
    moon_altitude_degrees: f64,
    /// How far the Sun is above the horizon.
    pub sun_altitude_degrees: f64,
}

impl SkyInstant {
    pub fn at(site: Site, unix_ms: u64) -> Option<Self> {
        let observer = Observer::at(site, planning_orientation(unix_ms, unix_ms), unix_ms).ok()?;
        let moon = moon_at_site(unix_ms, site)?;
        let sun = sun_position(unix_ms)?;
        Some(Self {
            moon_altitude_degrees: observer.observe(moon).ok()?.altitude_degrees,
            sun_altitude_degrees: observer.observe(sun).ok()?.altitude_degrees,
            phase_angle_degrees: 180.0 - separation_degrees(sun, moon),
            observer,
            moon,
        })
    }

    pub fn over(&self, target: IcrsPosition) -> Option<MoonlitSky> {
        Some(MoonlitSky {
            phase_angle_degrees: self.phase_angle_degrees,
            separation_degrees: separation_degrees(target, self.moon),
            moon_altitude_degrees: self.moon_altitude_degrees,
            target_altitude_degrees: self.observer.observe(target).ok()?.altitude_degrees,
        })
    }
}

/// How a rig's frames through one filter respond to moonlight. Both numbers
/// are shares of the background noise of a frame taken overhead in a dark
/// sky, as a variance: what sets how long an exposure has to be.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MoonlightResponse {
    /// What moonlight as bright as a dark sky overhead adds.
    pub moonlight: f64,
    /// The part that is sky, and so grows toward the horizon. The rest is
    /// the camera's.
    pub sky: f64,
}

impl MoonlightResponse {
    pub fn is_valid(&self) -> bool {
        self.moonlight.is_finite()
            && self.moonlight > 0.0
            && self.moonlight <= 1000.0
            && (0.0..=1.0).contains(&self.sky)
    }

    /// How many times longer to expose for the signal-to-noise ratio the
    /// same target and altitude give with the Moon down: 1 costs nothing.
    /// `None` when the model does not cover the sky.
    pub fn penalty(&self, sky: &MoonlitSky) -> Option<f64> {
        let dark = 1.0 + self.sky * (sky.dark_sky()? - 1.0);
        Some(1.0 + self.moonlight * sky.moonlight()? / dark)
    }

    /// The light a frame collects from the sky, in any one unit: compare two
    /// of them. Where the rig's frames did not tell its sky from its camera,
    /// all of their dark noise counts as sky, which gives moonlight the
    /// smallest part. `None` when the model does not cover the sky.
    pub fn sky_level(&self, sky: &MoonlitSky) -> Option<f64> {
        let share = match self.sky {
            share if share < LEAST_SKY_SHARE => 1.0,
            share => share,
        };
        Some(share * sky.dark_sky()? + self.moonlight * sky.moonlight()?)
    }

    /// The moonless exposure that matches `seconds` under this sky: all of
    /// it while the Moon is down, at any altitude. `None` when the model
    /// does not cover a sky with the Moon up.
    pub fn dark_equivalent(&self, sky: &MoonlitSky, seconds: f64) -> Option<f64> {
        if sky.moon_altitude_degrees <= 0.0 {
            return Some(seconds);
        }
        Some(seconds / self.penalty(sky)?)
    }
}
