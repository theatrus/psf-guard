//! The depth planes of the open picture: the nebulae and dust clouds that
//! lie nearer or farther than its main nebula, and masks of them.
//!
//! `psf_studio_scene::depth_planes` finds them with Seiza. It renders the
//! whole picture first, which takes seconds, so Studio runs it on a thread
//! from a copy of the document and keeps what it found in the document
//! when it ends. It starts only when a person, or an assistant, asks.

use super::Studio;
use crate::studio_model::{distance_words, DepthPlanes, DepthSide, ObjectMask, Row};
use gpui::{div, prelude::*, AnyElement, Context};
use psf_studio_scene::depth_planes::{
    find_depth_planes, DepthCatalogs, FindDepthPlanes, FoundDepthPlanes,
};
use psf_studio_scene::render::{FilesFolder, LayerFiles, NoFiles, RenderDocument, ResultsBeside};
use serde_json::{json, Value};
use uuid::Uuid;

/// What is done with the planes once they are found.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wanted {
    /// A new mask of the nearest plane.
    Mask,
    /// The list alone, for a mask there is.
    List,
}

/// What a search found, in a sentence.
fn found_words(found: &FoundDepthPlanes) -> String {
    let depth = &found.planes;
    let nebula = format!(
        "The main nebula is at {}, {}.",
        distance_words(depth.nebula_distance_pc),
        depth.nebula_basis
    );
    match depth.planes.len() {
        0 => format!(
            "{nebula} Nothing else on this picture lies at a distance of its own, so there is no depth plane to mask."
        ),
        count => format!(
            "{} found. {nebula}",
            super::panes::counted(count, "depth plane")
        ),
    }
}

/// Why the planes could not be found, and what a person can do about it.
fn refused_words(why: &str) -> String {
    format!("The depth planes could not be found: {why}")
}

impl Studio {
    /// Whether the open picture's depth planes are being found.
    pub(super) fn finding_depth(&self) -> bool {
        self.depth_finding.is_some()
    }

    /// What a search of the open picture needs, or why it cannot start.
    fn depth_search(
        &self,
    ) -> Result<impl FnOnce() -> Result<FoundDepthPlanes, String> + Send + use<>, String> {
        let store = self
            .store_path()
            .map(std::path::Path::to_path_buf)
            .ok_or("Open a picture first.")?;
        let document = self.document.clone();
        let files = self.layer_files_folder();
        let objects = super::settings::object_source();
        let object_distances = super::settings::object_distance_source();
        let star_distances = super::settings::star_distance_source();
        Ok(move || {
            let files: Box<dyn LayerFiles> = match files {
                Some(folder) => Box::new(FilesFolder(folder)),
                None => Box::new(NoFiles),
            };
            let started = std::time::Instant::now();
            let found = find_depth_planes(
                &document,
                &store,
                files.as_ref(),
                &ResultsBeside(store.clone()),
                &FindDepthPlanes {
                    sources: &psf_studio_core::tools::host::sources_folder(&store),
                    catalogs: DepthCatalogs {
                        objects: &objects,
                        object_distances: &object_distances,
                        star_distances: &star_distances,
                    },
                    // Studio asks no archive on its own: the star
                    // distances are a catalog a person installs.
                    online: false,
                    nebula_distance_pc: None,
                    render: RenderDocument::default(),
                },
            );
            if super::timing() {
                eprintln!("depth planes: {:.1} s", started.elapsed().as_secs_f64());
            }
            found
        })
    }

    /// Finds the open picture's depth planes, then does with them what is
    /// `wanted`. Planes the picture has are used as they are, unless
    /// `again` asks for a new search.
    pub(super) fn find_depth(&mut self, wanted: Wanted, again: bool, cx: &mut Context<Self>) {
        if !again && self.document.depth.is_some() {
            self.use_depth(wanted);
            return;
        }
        if self.finding_depth() {
            return;
        }
        let search = match self.depth_search() {
            Ok(search) => search,
            Err(why) => {
                self.say(&why);
                return;
            }
        };
        let picture = self.picture_id();
        self.depth_finding = Some(picture.clone());
        self.say("Finding what lies in front of the main nebula and behind it…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { search() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.depth_finding = None;
                // The planes are of the picture that was open.
                if this.picture_id() == picture {
                    match found {
                        Ok(found) => {
                            let words = found_words(&found);
                            this.document.set_depth_planes(found.planes);
                            this.say(&words);
                            this.use_depth(wanted);
                        }
                        Err(why) => this.say(&refused_words(&why)),
                    }
                }
                this.refresh_canvas();
                cx.notify();
            });
        })
        .detach();
    }

    /// Does what is `wanted` with the planes the picture has.
    fn use_depth(&mut self, wanted: Wanted) {
        let Some(depth) = self.document.depth.clone() else {
            return;
        };
        if wanted != Wanted::Mask {
            return;
        }
        // The nearest plane: what is most often lifted off a nebula is
        // the cloud in front of it.
        let Some(first) = depth.planes.first() else {
            self.say(&format!(
                "The main nebula is at {}. Nothing else on this picture lies at a distance of its own, so there is no depth plane to mask.",
                distance_words(depth.nebula_distance_pc)
            ));
            return;
        };
        if let Some(mask) = self.document.add_depth_plane_mask(first.id) {
            self.selected = Row::Mask(mask);
        }
    }

    /// The inspector's controls for a mask of depth planes: which planes
    /// it covers, with each one's distance, and how softly it ends.
    pub(super) fn depth_mask_block(
        &self,
        id: Uuid,
        of: &ObjectMask,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let depth = self.document.depth.as_ref();
        // What the mask covers, then the picture's other planes.
        let mut listed = of.objects.clone();
        listed.extend(
            depth
                .iter()
                .flat_map(|depth| &depth.planes)
                .filter(|plane| !of.covers(&plane.object_id()))
                .map(|plane| plane.as_object()),
        );
        let choices: Vec<AnyElement> = listed
            .into_iter()
            .enumerate()
            .map(|(index, object)| {
                let place = depth
                    .and_then(|depth| Some((depth, depth.plane_of_object(&object.id)?)))
                    .map(|(depth, plane)| depth.place_words(plane));
                let label = match place {
                    Some(place) => format!("{} · {place}", object.name),
                    None => object.name.clone(),
                };
                Self::act(
                    label,
                    ("mask-depth-plane", index),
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
        let mut rows = vec![div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .children(choices)
            .into_any_element()];
        if let Some(depth) = depth {
            rows.push(
                div()
                    .text_xs()
                    .child(format!(
                        "Main nebula: {}, {}",
                        distance_words(depth.nebula_distance_pc),
                        depth.nebula_basis
                    ))
                    .into_any_element(),
            );
        }
        rows.push(
            Self::button(
                if self.finding_depth() {
                    "Finding depth planes…"
                } else {
                    "Find again"
                },
                "mask-depth-find",
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                this.find_depth(Wanted::List, true, cx);
                cx.stop_propagation();
            }))
            .tooltip(super::top_bar::tip(
                "Find again",
                "Look for depth planes in the picture as it is now",
            ))
            .into_any_element(),
        );
        rows.push(
            self.labelled_slider(
                format!("Size {:.0}%", of.size * 100.0),
                super::SliderId::ObjectSize,
                super::sky_objects::object_size_position(of.size),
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
            Self::help("A depth plane is a nebula or a dust cloud that is nearer or farther than the picture's main nebula. The mask is white over the planes you choose, so a layer or an adjustment behind it changes only them. Distances come from the object catalog and from the distances Gaia measured for the stars, not from the picture's brightness. A plane's shape is approximate: paint on the mask to correct it. Size 100% is the shape as found, and Soft edge sets how gradually the mask ends. To change everything except the planes, set the layer's Shows where to Weak.")
                .map(IntoElement::into_any_element),
        );
        rows
    }

    /// The open picture's depth planes, for the control socket: those it
    /// has, or those a search finds now when it has none or `again` asks.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_depth_planes(&mut self, again: bool) -> Result<Value, String> {
        let mut said = None;
        if again || self.document.depth.is_none() {
            let found = self.depth_search()?().map_err(|why| refused_words(&why))?;
            said = Some(json!({
                "stars": found.stars,
                "stars_with_distance": found.stars_with_distance,
                "notes": found.notes,
                "warnings": found.warnings,
            }));
            self.document.set_depth_planes(found.planes);
        }
        let depth = self.document.depth.as_ref().ok_or("no depth planes")?;
        Ok(json!({
            "main_nebula": {
                "distance_pc": depth.nebula_distance_pc,
                "basis": depth.nebula_basis,
            },
            "planes": depth_json(depth),
            "search": said,
        }))
    }

    /// Adds a mask of the depth planes `planes` names, by id or name, or
    /// of every plane on `side` of the main nebula, for the control
    /// socket. Returns the mask's id.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_depth_mask(
        &mut self,
        planes: &[String],
        side: Option<&str>,
    ) -> Result<Uuid, String> {
        self.control_depth_planes(false)?;
        let depth = self.document.depth.clone().ok_or("no depth planes")?;
        let mask = match side {
            Some(side) => {
                let side = match side {
                    "in_front" => DepthSide::InFront,
                    "behind" => DepthSide::Behind,
                    other => {
                        return Err(format!(
                            "`{other}` is no side; the sides are in_front and behind"
                        ))
                    }
                };
                self.document
                    .add_depth_side_mask(side)
                    .ok_or_else(|| format!("no depth plane lies {}", side.words()))?
            }
            None => {
                let mut chosen = Vec::new();
                for name in planes {
                    chosen.push(
                        depth
                            .plane_named(name)
                            .ok_or_else(|| format!("this picture has no depth plane `{name}`"))?,
                    );
                }
                let mut chosen = chosen.into_iter();
                let first = chosen
                    .next()
                    .or(depth.planes.first())
                    .ok_or("this picture has no depth planes")?;
                let mask = self
                    .document
                    .add_depth_plane_mask(first.id)
                    .ok_or("the depth plane is gone")?;
                for plane in chosen {
                    if let Some(mask) = self.document.mask_mut(mask) {
                        mask.toggle_object(&plane.as_object());
                    }
                }
                mask
            }
        };
        self.selected = Row::Mask(mask);
        Ok(mask)
    }
}

/// The planes as the control socket lists them.
fn depth_json(depth: &DepthPlanes) -> Value {
    json!(depth
        .planes
        .iter()
        .map(|plane| json!({
            "id": plane.id,
            "name": plane.name,
            "distance_pc": plane.distance_pc,
            "basis": plane.basis,
            "side": match depth.side(plane) {
                DepthSide::InFront => "in_front",
                DepthSide::Behind => "behind",
            },
            "dark": plane.dark,
            "object": plane.object,
            "share": plane.share,
            "center": plane.center,
            "radii": plane.radii,
        }))
        .collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_that_finds_nothing_says_where_the_main_nebula_is() {
        let found = FoundDepthPlanes {
            planes: DepthPlanes {
                nebula_distance_pc: 2000.0,
                nebula_basis: "the distance of Nebula A (measured)".to_string(),
                planes: Vec::new(),
            },
            stars: 10,
            stars_with_distance: 9,
            warnings: Vec::new(),
            notes: Vec::new(),
        };
        let words = found_words(&found);
        assert!(
            words.starts_with("The main nebula is at 2,000 pc (6,520 ly)"),
            "{words}"
        );
        assert!(words.contains("no depth plane to mask"), "{words}");
    }
}
