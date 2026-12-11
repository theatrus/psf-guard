//! The galaxies, nebulae and clusters of the object catalog on the open
//! picture: a mask of them, and the regions they give a background
//! extraction to keep out.
//!
//! They are found on a thread, since the stack may have to be plate solved
//! first, and kept until another picture is opened.

use super::Studio;
use crate::studio_model::{ObjectMask, Row, SharedMask};
use gpui::{div, prelude::*, AnyElement, Context};
use psf_studio_core::calibration::{
    read_solve, solve_stack_file, write_solve, FirstStack, KeptSolve, PointingHint,
};
use psf_studio_core::sky_objects::{objects_on, SkyObject};
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

/// The objects of a mask's list that show before **Show all**.
const FEW_OBJECTS: usize = 12;

/// The objects on one picture.
#[derive(Default)]
pub(super) struct PictureObjects {
    /// The picture they are on, as [`Studio::picture_id`] gives it.
    picture: Option<super::tools::PictureId>,
    /// What was found: the largest object first.
    found: Vec<SkyObject>,
    /// Whether they are being found now.
    looking: bool,
    /// Whether a mask's list shows all of them.
    all: bool,
}

/// What is done with the objects once they are found.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wanted {
    /// A new mask of the main one.
    Mask,
    /// A list to choose from, for a mask there is.
    List,
    /// Regions the Background extraction step keeps out.
    Regions(Uuid),
}

/// Finds the objects on the picture whose sources are in `folder`. Plate
/// solves the picture's first stack when nothing has.
fn find(folder: &Path, (width, height): (usize, usize)) -> Result<Vec<SkyObject>, String> {
    let first = FirstStack::read(folder)?;
    let solved = read_solve::<KeptSolve>(folder, &first.identity).is_some_and(|solve| {
        first
            .layout
            .as_ref()
            .is_some_and(|layout| solve.on_stack(layout).is_ok())
    });
    if !solved {
        let stacks = psf_studio_core::prepare::stacks_of_sources(folder)
            .map_err(|error| format!("{error:#}"))?;
        let stack = stacks.first().ok_or("the picture has no stacks")?;
        let catalogs = super::settings::solve_folder();
        let solve = solve_stack_file(&stack.path, PointingHint::default(), catalogs.as_deref())
            .map_err(|why| format!("the picture could not be plate solved: {why}"))?;
        write_solve(folder, &first.identity, &solve).map_err(|error| format!("{error:#}"))?;
    }
    objects_on(folder, width, height, &super::settings::object_source())
}

/// The object a new mask starts with: the largest whose center is on the
/// picture, or the largest.
fn main_object(objects: &[SkyObject], (width, height): (usize, usize)) -> Option<&SkyObject> {
    objects
        .iter()
        .find(|object| {
            (0.0..width as f32).contains(&object.center[0])
                && (0.0..height as f32).contains(&object.center[1])
        })
        .or(objects.first())
}

impl Studio {
    /// The open picture's size in pixels.
    fn picture_pixels(&self) -> (usize, usize) {
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        (width as usize, height as usize)
    }

    /// The objects found on the open picture; `None` when they have not
    /// been looked for.
    pub(super) fn objects_found(&self) -> Option<&[SkyObject]> {
        let known = self.sky.picture.is_some() && self.sky.picture == Some(self.picture_id());
        known.then_some(self.sky.found.as_slice())
    }

    /// Whether the objects of the catalog are being found.
    pub(super) fn looking_for_objects(&self) -> bool {
        self.sky.looking
    }

    /// Finds the objects on the open picture, then does with them what is
    /// `wanted`.
    pub(super) fn find_objects(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        if self.objects_found().is_some() {
            self.use_objects(wanted);
            return;
        }
        if self.sky.looking {
            return;
        }
        let Some(store) = self.store_path() else {
            self.say("Open a picture first.");
            return;
        };
        let folder = psf_studio_core::tools::host::sources_folder(store);
        let size = self.picture_pixels();
        let picture = self.picture_id();
        self.sky.looking = true;
        self.say("Finding the objects on this picture…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { find(&folder, size) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sky.looking = false;
                // The objects are of the picture that was open.
                if this.picture_id() == picture {
                    match found {
                        Ok(found) => {
                            this.sky.picture = Some(picture);
                            this.sky.found = found;
                            this.sky.all = false;
                            this.use_objects(wanted);
                        }
                        Err(why) => this.say(&no_objects_words(&why)),
                    }
                }
                this.refresh_canvas();
                cx.notify();
            });
        })
        .detach();
    }

    /// Does what is `wanted` with the objects found.
    fn use_objects(&mut self, wanted: Wanted) {
        let found = self.objects_found().unwrap_or_default().to_vec();
        if found.is_empty() {
            self.say("The catalog lists no galaxy, nebula or cluster on this picture.");
            return;
        }
        match wanted {
            Wanted::Mask => {
                let Some(object) = main_object(&found, self.picture_pixels()) else {
                    return;
                };
                let mask = self.document.add_mask(SharedMask::of_object(object));
                self.selected = Row::Mask(mask);
                self.say(&format!(
                    "{} on this picture. Choose which ones the mask covers.",
                    super::panes::counted(found.len(), "object")
                ));
            }
            Wanted::List => self.say(&format!(
                "{} on this picture.",
                super::panes::counted(found.len(), "object")
            )),
            Wanted::Regions(step) => {
                let (width, height) = self.picture_pixels();
                let regions = found
                    .iter()
                    .flat_map(|object| object.protected_regions(width, height))
                    .filter_map(|region| serde_json::to_value(region).ok())
                    .collect();
                let added = self.add_protected_regions(step, regions);
                self.say(&match added {
                    0 => "No object is large enough to need protecting, or all of them are protected already.".to_string(),
                    _ => format!(
                        "Added {}. The change takes effect when the tools run.",
                        super::panes::counted(added, "protected region")
                    ),
                });
            }
        }
    }

    /// The inspector's controls for a mask of objects: which ones it
    /// covers, how much of each, and how softly.
    pub(super) fn object_mask_block(
        &self,
        id: Uuid,
        of: &ObjectMask,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // What the mask covers, then the rest of what was found.
        let mut listed: Vec<SkyObject> = of.objects.clone();
        listed.extend(
            self.objects_found()
                .unwrap_or_default()
                .iter()
                .filter(|object| !of.covers(&object.id))
                .cloned(),
        );
        let total = listed.len();
        let few = !self.sky.all && total > FEW_OBJECTS;
        if few {
            listed.truncate(FEW_OBJECTS.max(of.objects.len()));
        }
        let hidden = total - listed.len();
        let choices: Vec<AnyElement> = listed
            .into_iter()
            .enumerate()
            .map(|(index, object)| {
                Self::act(
                    object.label(),
                    ("mask-object", index),
                    of.covers(&object.id),
                    cx,
                    move |this| {
                        if let Some(mask) = this.document.mask_mut(id) {
                            mask.toggle_object(&object);
                        }
                    },
                )
                .into_any_element()
            })
            .collect();
        let mut rows = vec![
            Self::heading("1 · Catalog objects").into_any_element(),
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(choices)
                .into_any_element(),
        ];
        if hidden > 0 {
            rows.push(
                Self::act(
                    format!("Show {hidden} more"),
                    "mask-objects-all",
                    false,
                    cx,
                    |this| this.sky.all = true,
                )
                .into_any_element(),
            );
        }
        if self.objects_found().is_none() {
            rows.push(
                Self::button(
                    if self.looking_for_objects() {
                        "Finding objects…"
                    } else {
                        "Find other objects"
                    },
                    "mask-objects-find",
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_menu = None;
                    this.find_objects(Wanted::List, cx);
                    cx.stop_propagation();
                }))
                .into_any_element(),
            );
        }
        rows.push(
            self.labelled_slider(
                format!("Size {:.0}%", of.size * 100.0),
                super::SliderId::ObjectSize,
                object_size_position(of.size),
                cx,
            )
            .into_any_element(),
        );
        rows.push(
            self.labelled_slider(
                format!("Soft edge {:.0}%", of.softness * 100.0),
                super::SliderId::ObjectSoftness,
                of.softness,
                cx,
            )
            .into_any_element(),
        );
        rows.extend(
            Self::help("The mask is white over the objects you choose. Their places and sizes come from the catalog and the picture's plate solution, not from the picture itself. Size 100% is the catalog's size. Make it smaller to cover only the core, or larger to take in a faint halo. Soft edge sets how gradually the mask ends. To change everything except the objects, set the layer's Shows where to Weak.")
                .map(IntoElement::into_any_element),
        );
        rows
    }

    /// The objects on the open picture, for the control socket: what is
    /// kept, or what a plate solve that is kept finds.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_objects(&mut self) -> Result<Value, String> {
        if self.objects_found().is_none() {
            let store = self.store_path().ok_or("no picture is open")?;
            let folder = psf_studio_core::tools::host::sources_folder(store);
            let (width, height) = self.picture_pixels();
            let found = objects_on(&folder, width, height, &super::settings::object_source())
                .map_err(|why| no_objects_words(&why))?;
            self.sky.picture = Some(self.picture_id());
            self.sky.found = found;
        }
        let found = self.objects_found().unwrap_or_default();
        Ok(json!(found
            .iter()
            .map(|object| json!({
                "id": object.id,
                "name": object.label(),
                "kind": object.kind,
                "center": object.center,
                "radii": object.radii,
                "rotation_degrees": object.rotation.to_degrees(),
            }))
            .collect::<Vec<_>>()))
    }

    /// Adds a mask of the objects `ids` names, or of the main object when
    /// it names none, for the control socket. Returns the mask's id.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_object_mask(&mut self, ids: &[String]) -> Result<Uuid, String> {
        self.control_objects()?;
        let found = self.objects_found().unwrap_or_default().to_vec();
        let mut chosen = Vec::new();
        for id in ids {
            let object = found
                .iter()
                .find(|object| object.id == *id || object.name.eq_ignore_ascii_case(id))
                .ok_or_else(|| format!("the catalog lists no object `{id}` on this picture"))?;
            chosen.push(object);
        }
        if chosen.is_empty() {
            chosen.extend(main_object(&found, self.picture_pixels()));
        }
        let mut chosen = chosen.into_iter();
        let first = chosen
            .next()
            .ok_or("the catalog lists no galaxy, nebula or cluster on this picture")?;
        let mut mask = SharedMask::of_object(first);
        for object in chosen {
            mask.toggle_object(object);
        }
        let id = self.document.add_mask(mask);
        self.selected = Row::Mask(id);
        Ok(id)
    }
}

/// Why no objects were found, and what a person can do about it.
fn no_objects_words(why: &str) -> String {
    let next = if why.contains("objects.bin") || why.contains("star catalog") {
        " Install it in Settings."
    } else {
        ""
    };
    format!("No objects were found: {why}.{next}")
}

/// Where the Size slider stands for a mask's size: even steps in powers
/// of two.
pub(super) fn object_size_position(size: f32) -> f32 {
    let [least, most] = ObjectMask::SIZES;
    (size.clamp(least, most) / least).ln() / (most / least).ln()
}

/// The size a position of the slider gives, to a whole percent.
pub(super) fn object_size_at(position: f32) -> f32 {
    let [least, most] = ObjectMask::SIZES;
    let size = least * (most / least).powf(position.clamp(0.0, 1.0));
    (size * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(name: &str, center: [f32; 2], radius: f32) -> SkyObject {
        SkyObject {
            id: name.into(),
            name: name.into(),
            common_name: String::new(),
            kind: "galaxy".into(),
            center,
            radii: [radius; 2],
            rotation: 0.0,
            outlines: Vec::new(),
            discs: Vec::new(),
        }
    }

    #[test]
    fn the_main_object_is_the_largest_centered_on_the_picture() {
        let objects = [
            object("off the edge", [-20.0, 50.0], 90.0),
            object("the target", [60.0, 50.0], 40.0),
            object("small", [10.0, 10.0], 8.0),
        ];
        let size = (100, 100);
        assert_eq!(main_object(&objects, size).unwrap().name, "the target");
        assert_eq!(
            main_object(&objects[..1], size).unwrap().name,
            "off the edge"
        );
        assert!(main_object(&[], size).is_none());
    }

    #[test]
    fn the_size_slider_reads_back_what_it_set() {
        for size in [0.1, 0.5, 1.0, 2.0, 3.0] {
            assert_eq!(object_size_at(object_size_position(size)), size);
        }
    }

    #[test]
    fn a_missing_catalog_says_where_to_install_it() {
        let words = no_objects_words("the object catalog (objects.bin) is not installed");
        assert!(words.ends_with("Install it in Settings."), "{words}");
        assert!(!no_objects_words("the first stack has no plate solve").contains("Install"));
    }
}
