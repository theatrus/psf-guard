//! The depth planes of a picture: the nebulae and dust clouds that lie
//! nearer or farther than the picture's main nebula, each with its distance
//! and the part of the picture it covers.
//!
//! Seiza finds them from the catalog's distances and from the distances of
//! the stars Gaia measured (`psf_studio_scene::depth_planes`). The document
//! keeps what was found, so a mask made from a plane, and later a video
//! that flies through the picture, read the same planes.
//!
//! A plane's part of the picture is kept as discs, each a center and a
//! radius in the picture's pixels, as a mask of catalog objects keeps an
//! outline ([`crate::sky_objects::covering_discs`]).

use super::{Document, MaskShape, ObjectMask, SharedMask};
use crate::sky_objects::SkyObject;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One parsec in light-years.
const LIGHT_YEARS: f64 = 3.261_563_777;

/// A distance in parsecs as a person reads it, with light-years beside it:
/// `420 pc (1,370 ly)`.
pub fn distance_words(parsecs: f64) -> String {
    if !(parsecs.is_finite() && parsecs > 0.0) {
        return "no distance".to_string();
    }
    format!(
        "{} pc ({} ly)",
        rounded(parsecs),
        rounded(parsecs * LIGHT_YEARS)
    )
}

/// A number to three figures, with commas between thousands: 1,370.
fn rounded(value: f64) -> String {
    let figures = value.abs().log10().floor() as i32;
    let step = 10_f64.powi((figures - 2).max(0));
    let whole = ((value / step).round() * step) as u64;
    let digits = whole.to_string();
    let mut words = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    words
}

/// A nebula or a dust cloud at a distance of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DepthPlane {
    pub id: Uuid,
    /// The plane's name: the catalog's name for a nebula, or what Seiza
    /// calls a cloud it found.
    pub name: String,
    /// The plane's distance, in parsecs. A person may change it.
    pub distance_pc: f64,
    /// How the distance was found, in Seiza's words, such as "measured" or
    /// the object it was borrowed from. "given" once a person changed it.
    pub basis: String,
    /// Whether the plane is a dark cloud, which dims what lies behind it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dark: bool,
    /// The catalog object whose distance places the plane, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    /// The share of the picture the plane covers, from 0 to 1.
    pub share: f32,
    /// The center of the box around the plane, and half the box's width
    /// and height, in the picture's pixels.
    pub center: [f32; 2],
    pub radii: [f32; 2],
    /// The plane's part of the picture, as discs: each a center and a
    /// radius in the picture's pixels.
    pub discs: Vec<[f32; 3]>,
}

impl DepthPlane {
    /// The id a mask of objects knows the plane by.
    pub fn object_id(&self) -> String {
        format!("depth:{}", self.id)
    }

    /// The plane as a mask of objects covers it.
    pub fn as_object(&self) -> SkyObject {
        SkyObject {
            id: self.object_id(),
            name: self.name.clone(),
            common_name: String::new(),
            kind: if self.dark {
                "dark cloud".to_string()
            } else {
                "nebula".to_string()
            },
            center: self.center,
            radii: self.radii,
            rotation: 0.0,
            outlines: Vec::new(),
            discs: self.discs.clone(),
        }
    }
}

/// Where a plane lies, seen from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthSide {
    /// Nearer than the main nebula.
    InFront,
    /// Farther than the main nebula.
    Behind,
}

impl DepthSide {
    /// The side in words, for a row and a mask's name.
    pub fn words(self) -> &'static str {
        match self {
            Self::InFront => "in front of the main nebula",
            Self::Behind => "behind the main nebula",
        }
    }
}

/// The depth planes found on a picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DepthPlanes {
    /// The distance of the main nebula, in parsecs: the rest of the
    /// picture, which every plane is in front of or behind.
    pub nebula_distance_pc: f64,
    /// How that distance was found, in Seiza's words.
    pub nebula_basis: String,
    /// The planes, nearest first.
    pub planes: Vec<DepthPlane>,
}

impl DepthPlanes {
    /// The planes in order of distance, nearest first.
    pub fn nearest_first(mut self) -> Self {
        self.planes
            .sort_by(|a, b| a.distance_pc.total_cmp(&b.distance_pc));
        self
    }

    /// The side of the main nebula `plane` lies on.
    pub fn side(&self, plane: &DepthPlane) -> DepthSide {
        if plane.distance_pc < self.nebula_distance_pc {
            DepthSide::InFront
        } else {
            DepthSide::Behind
        }
    }

    /// The plane with this id.
    pub fn plane(&self, id: Uuid) -> Option<&DepthPlane> {
        self.planes.iter().find(|plane| plane.id == id)
    }

    /// The plane a mask of objects knows by `object_id`.
    pub fn plane_of_object(&self, object_id: &str) -> Option<&DepthPlane> {
        self.planes
            .iter()
            .find(|plane| plane.object_id() == object_id)
    }

    /// The plane with this id, or with this name in any case.
    pub fn plane_named(&self, name: &str) -> Option<&DepthPlane> {
        self.planes
            .iter()
            .find(|plane| plane.id.to_string() == name || plane.name.eq_ignore_ascii_case(name))
    }

    /// The planes on one side of the main nebula.
    pub fn on_side(&self, side: DepthSide) -> impl Iterator<Item = &DepthPlane> {
        self.planes
            .iter()
            .filter(move |plane| self.side(plane) == side)
    }

    /// Where `plane` lies, for its row: `420 pc (1,370 ly), in front of
    /// the main nebula`.
    pub fn place_words(&self, plane: &DepthPlane) -> String {
        format!(
            "{}, {}",
            distance_words(plane.distance_pc),
            self.side(plane).words()
        )
    }
}

impl SharedMask {
    /// A mask of depth planes, with soft edges, named `name`.
    fn of_depth_planes<'a>(name: String, planes: impl Iterator<Item = &'a DepthPlane>) -> Self {
        Self {
            name,
            // Nothing computed from inputs: the planes are the mask.
            expression: Some("0".to_string()),
            shape: MaskShape::Value,
            smoothing: 0.0,
            objects: Some(ObjectMask {
                depth_planes: true,
                ..ObjectMask::of(planes.map(DepthPlane::as_object).collect())
            }),
            ..Self::new(Vec::new())
        }
    }

    /// Whether the mask covers depth planes, and not objects chosen from
    /// the catalog.
    pub fn is_of_depth_planes(&self) -> bool {
        self.objects.as_ref().is_some_and(|of| of.depth_planes)
    }
}

impl Document {
    /// Keeps the depth planes found on the picture, in place of those it
    /// had. A mask made from an earlier plane keeps the part of the
    /// picture it covers.
    pub fn set_depth_planes(&mut self, found: DepthPlanes) {
        self.depth = Some(found.nearest_first());
    }

    /// Forgets the picture's depth planes. Masks made from them stay.
    pub fn clear_depth_planes(&mut self) {
        self.depth = None;
    }

    /// Sets the distance of the plane `id`, in parsecs, and returns
    /// whether there is such a plane and the distance is one.
    pub fn set_depth_plane_distance(&mut self, id: Uuid, parsecs: f64) -> bool {
        if !(parsecs.is_finite() && parsecs > 0.0) {
            return false;
        }
        let Some(depth) = self.depth.as_mut() else {
            return false;
        };
        let Some(plane) = depth.planes.iter_mut().find(|plane| plane.id == id) else {
            return false;
        };
        plane.distance_pc = parsecs;
        plane.basis = "given".to_string();
        depth
            .planes
            .sort_by(|a, b| a.distance_pc.total_cmp(&b.distance_pc));
        true
    }

    /// Adds a mask of the depth plane `id` and returns the mask's id.
    /// `None` when the picture has no such plane.
    pub fn add_depth_plane_mask(&mut self, id: Uuid) -> Option<Uuid> {
        let depth = self.depth.as_ref()?;
        let plane = depth.plane(id)?;
        let name = format!("{}, {}", plane.name, distance_words(plane.distance_pc));
        let mask = SharedMask::of_depth_planes(name, std::iter::once(plane));
        Some(self.add_mask(mask))
    }

    /// Adds one mask of every plane on `side` of the main nebula and
    /// returns the mask's id. `None` when no plane lies there.
    pub fn add_depth_side_mask(&mut self, side: DepthSide) -> Option<Uuid> {
        let depth = self.depth.as_ref()?;
        depth.on_side(side).next()?;
        let name = match side {
            DepthSide::InFront => "In front of the main nebula",
            DepthSide::Behind => "Behind the main nebula",
        };
        let mask = SharedMask::of_depth_planes(name.to_string(), depth.on_side(side));
        Some(self.add_mask(mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(name: &str, parsecs: f64) -> DepthPlane {
        DepthPlane {
            id: Uuid::new_v4(),
            name: name.to_string(),
            distance_pc: parsecs,
            basis: "measured".to_string(),
            dark: false,
            object: None,
            share: 0.1,
            center: [50.0, 40.0],
            radii: [20.0, 10.0],
            discs: vec![[50.0, 40.0, 10.0]],
        }
    }

    fn found() -> DepthPlanes {
        DepthPlanes {
            nebula_distance_pc: 800.0,
            nebula_basis: "measured".to_string(),
            planes: vec![
                plane("Far", 2400.0),
                plane("Near", 140.0),
                plane("Mid", 420.0),
            ],
        }
    }

    #[test]
    fn distances_read_in_parsecs_and_light_years() {
        assert_eq!(distance_words(420.0), "420 pc (1,370 ly)");
        assert_eq!(distance_words(1234.0), "1,230 pc (4,020 ly)");
        assert_eq!(distance_words(7.4), "7 pc (24 ly)");
        assert_eq!(distance_words(f64::NAN), "no distance");
    }

    #[test]
    fn planes_are_kept_nearest_first_and_know_their_side() {
        let mut document = Document::new("Depth");
        document.set_depth_planes(found());
        let depth = document.depth.as_ref().unwrap();
        let names: Vec<&str> = depth
            .planes
            .iter()
            .map(|plane| plane.name.as_str())
            .collect();
        assert_eq!(names, ["Near", "Mid", "Far"]);
        assert_eq!(depth.side(&depth.planes[0]), DepthSide::InFront);
        assert_eq!(depth.side(&depth.planes[2]), DepthSide::Behind);
        assert_eq!(
            depth.place_words(&depth.planes[1]),
            "420 pc (1,370 ly), in front of the main nebula"
        );
    }

    #[test]
    fn a_plane_becomes_a_mask_that_covers_its_discs() {
        let mut document = Document::new("Depth");
        document.set_depth_planes(found());
        let near = document.depth.as_ref().unwrap().planes[0].clone();
        let id = document.add_depth_plane_mask(near.id).unwrap();
        let mask = document.mask(id).unwrap();
        assert_eq!(mask.name, "Near, 140 pc (457 ly)");
        assert!(mask.is_of_depth_planes() && mask.is_placed());
        assert_eq!(mask.objects.as_ref().unwrap().objects[0].discs, near.discs);
        assert!(!mask.added_parts().is_empty());
        assert!(document.add_depth_plane_mask(Uuid::new_v4()).is_none());
        // With its last plane left out it is still a mask of depth planes.
        let mask = document.mask_mut(id).unwrap();
        mask.toggle_object(&near.as_object());
        assert!(mask.objects.as_ref().unwrap().objects.is_empty());
        assert!(mask.is_of_depth_planes());
        // The plane keeps its discs when it is put back.
        mask.toggle_object(&near.as_object());
        assert_eq!(mask.objects.as_ref().unwrap().objects[0].discs, near.discs);
    }

    #[test]
    fn one_mask_covers_every_plane_on_a_side() {
        let mut document = Document::new("Depth");
        document.set_depth_planes(found());
        let id = document.add_depth_side_mask(DepthSide::InFront).unwrap();
        let mask = document.mask(id).unwrap();
        assert_eq!(mask.name, "In front of the main nebula");
        assert_eq!(mask.objects.as_ref().unwrap().objects.len(), 2);
        // A picture with nothing behind the nebula gets no such mask.
        document.depth.as_mut().unwrap().planes.pop();
        assert!(document.add_depth_side_mask(DepthSide::Behind).is_none());
    }

    #[test]
    fn a_changed_distance_moves_a_plane_to_its_place_in_the_list() {
        let mut document = Document::new("Depth");
        document.set_depth_planes(found());
        let near = document.depth.as_ref().unwrap().planes[0].id;
        assert!(document.set_depth_plane_distance(near, 3000.0));
        let depth = document.depth.as_ref().unwrap();
        assert_eq!(depth.planes[2].id, near);
        assert_eq!(depth.planes[2].basis, "given");
        assert_eq!(depth.side(&depth.planes[2]), DepthSide::Behind);
        assert!(!document.set_depth_plane_distance(near, -1.0));
    }

    #[test]
    fn the_history_says_what_changed_about_the_planes() {
        let before = Document::new("Depth");
        let mut found_planes = before.clone();
        found_planes.set_depth_planes(found());
        assert_eq!(
            super::super::describe_edit(&before, &found_planes),
            "Found 3 depth planes"
        );
        let mut moved = found_planes.clone();
        let near = moved.depth.as_ref().unwrap().planes[0].id;
        moved.set_depth_plane_distance(near, 3000.0);
        assert_eq!(
            super::super::describe_edit(&found_planes, &moved),
            "Changed a depth plane's distance"
        );
        moved.clear_depth_planes();
        assert_eq!(
            super::super::describe_edit(&found_planes, &moved),
            "Forgot the depth planes"
        );
    }

    #[test]
    fn a_document_without_depth_planes_writes_none() {
        let mut document = Document::new("Depth");
        assert!(!document.to_json().contains("depth"));
        document.set_depth_planes(found());
        let read = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(read.depth, document.depth);
    }
}
