//! The depth planes of the open picture: the nebulae and dust clouds that
//! lie nearer or farther than its main nebula, and masks of them.
//!
//! `psf_studio_scene::depth_planes` finds them with Seiza. It renders the
//! whole picture first, which takes seconds, so Studio runs the search on
//! a thread from a copy of the document, and the window's tick keeps what
//! it found in the document when it ends. A search starts only when a
//! person, or an assistant, asks, and either can stop it.

use super::Studio;
use crate::studio_model::{distance_words, DepthPlanes, DepthSide, ObjectMask, Row};
use gpui::{div, prelude::*, AnyElement, Context};
use psf_studio_scene::depth_planes::{
    find_depth_planes, DepthCatalogs, FindDepthPlanes, FoundDepthPlanes,
};
use psf_studio_scene::render::{FilesFolder, LayerFiles, NoFiles, RenderDocument, ResultsBeside};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// A search for a picture's depth planes that is under way.
pub(super) struct DepthFinding {
    /// The picture searched: what is found is of that picture only.
    picture: super::tools::PictureId,
    wanted: Wanted,
    stop: AtomicBool,
    done: Mutex<Option<Result<FoundDepthPlanes, String>>>,
}

/// How the last search of a picture ended, for the control socket.
pub(super) struct DepthSearched {
    picture: super::tools::PictureId,
    /// What Seiza said about the search, or why it found nothing.
    said: Result<Value, String>,
}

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
        run: Arc<DepthFinding>,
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
                    render: RenderDocument {
                        stop: Some(psf_studio_core::tools::host::CancelSignal::new(move || {
                            run.stop.load(Ordering::Relaxed)
                        })),
                        ..RenderDocument::default()
                    },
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
    pub(super) fn find_depth(&mut self, wanted: Wanted, again: bool) {
        if !again && self.document.depth.is_some() {
            self.use_depth(wanted);
            return;
        }
        if let Err(why) = self.start_depth_search(wanted) {
            self.say(&why);
        }
    }

    /// Starts a search of the open picture on a thread, or says why it
    /// cannot start. `follow_depth_search` takes in what it finds.
    pub(super) fn start_depth_search(&mut self, wanted: Wanted) -> Result<(), String> {
        if self.finding_depth() {
            return Err("The depth planes are already being found.".to_string());
        }
        let run = Arc::new(DepthFinding {
            picture: self.picture_id(),
            wanted,
            stop: AtomicBool::new(false),
            done: Mutex::new(None),
        });
        let search = self.depth_search(run.clone())?;
        self.depth_finding = Some(run.clone());
        self.say("Finding what lies in front of the main nebula and behind it…");
        std::thread::spawn(move || {
            let found = search();
            *run.done.lock().expect("depth search result") = Some(found);
        });
        Ok(())
    }

    /// Stops the search under way, if any. The picture keeps the planes
    /// it had.
    pub(super) fn stop_depth_search(&mut self) {
        if let Some(run) = &self.depth_finding {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Takes in a search that ended: keeps the planes it found in the
    /// document, says what it found, and does what was wanted with them.
    pub(super) fn follow_depth_search(&mut self) {
        let Some(run) = self.depth_finding.clone() else {
            return;
        };
        let Some(done) = run.done.lock().expect("depth search result").take() else {
            return;
        };
        self.depth_finding = None;
        // The planes are of the picture that was open.
        if run.picture != self.picture_id() {
            return;
        }
        if run.stop.load(Ordering::Relaxed) {
            self.depth_searched = None;
            self.say("Stopped finding the depth planes. Nothing was changed.");
            return;
        }
        let said = match done {
            Ok(found) => {
                let words = found_words(&found);
                let said = json!({
                    "stars": found.stars,
                    "stars_with_distance": found.stars_with_distance,
                    "notes": found.notes,
                    "warnings": found.warnings,
                });
                self.document.set_depth_planes(found.planes);
                self.say(&words);
                self.use_depth(run.wanted);
                self.refresh_canvas();
                Ok(said)
            }
            Err(why) => {
                let words = refused_words(&why);
                self.say(&words);
                Err(words)
            }
        };
        self.depth_searched = Some(DepthSearched {
            picture: run.picture.clone(),
            said,
        });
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
            self.show_depth_mask(mask);
        }
    }

    /// Brings the planes of the depth mask `id`, just selected, into view.
    /// Selecting a mask shows it beside the picture, each in a pane half
    /// as wide, and a plane found by a search can lie anywhere: when the
    /// panes would not show all the mask's planes, the view is fitted to
    /// the whole picture.
    pub(super) fn show_depth_mask(&mut self, id: Uuid) {
        self.refresh_canvas();
        let Some(of) = self
            .document
            .mask(id)
            .and_then(|mask| mask.objects.as_ref())
        else {
            return;
        };
        // The box about every plane the mask covers.
        let mut bounds: Option<[[f64; 2]; 2]> = None;
        for object in &of.objects {
            for axis in 0..2 {
                let reach = f64::from(object.radii[axis] * of.size);
                let (low, high) = (
                    f64::from(object.center[axis]) - reach,
                    f64::from(object.center[axis]) + reach,
                );
                let bounds = bounds.get_or_insert([[low, high]; 2]);
                bounds[axis] = [bounds[axis][0].min(low), bounds[axis][1].max(high)];
            }
        }
        let Some(bounds) = bounds else {
            return;
        };
        let panes = self.places.len();
        self.canvas.edit(|canvas| {
            canvas.fit_unless_in_view(
                panes,
                bounds.map(|[low, high]| (low + high) / 2.0),
                bounds.map(|[low, high]| (high - low) / 2.0),
            );
        });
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
        let finding = self.finding_depth();
        rows.push(
            Self::button(
                if finding {
                    "Stop finding"
                } else {
                    "Find again"
                },
                "mask-depth-find",
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = None;
                if finding {
                    this.stop_depth_search();
                } else {
                    this.find_depth(Wanted::List, true);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .tooltip(if finding {
                super::top_bar::tip("Stop finding", "Stop looking for depth planes")
            } else {
                super::top_bar::tip(
                    "Find again",
                    "Look for depth planes in the picture as it is now",
                )
            })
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

    /// The open picture's depth planes, for the control socket. With none
    /// kept, or when `again` asks, a search starts unless `start` is
    /// false, and the answer is that it is `searching`: ask again when
    /// Studio is idle. With `start` false and no planes, the answer is
    /// why the last search found none.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_depth_planes(
        &mut self,
        again: bool,
        start: bool,
    ) -> Result<Value, String> {
        if self.finding_depth() {
            return Ok(json!({ "searching": true }));
        }
        if start && (again || self.document.depth.is_none()) {
            self.start_depth_search(Wanted::List)?;
            return Ok(json!({ "searching": true }));
        }
        let picture = self.picture_id();
        let searched = self
            .depth_searched
            .as_ref()
            .filter(|searched| searched.picture == picture)
            .map(|searched| searched.said.clone());
        let Some(depth) = self.document.depth.as_ref() else {
            return Err(match searched {
                Some(Err(why)) => why,
                _ => "This picture's depth planes have not been found yet.".to_string(),
            });
        };
        Ok(json!({
            "main_nebula": {
                "distance_pc": depth.nebula_distance_pc,
                "basis": depth.nebula_basis,
            },
            "planes": depth_json(depth),
            "search": searched.and_then(Result::ok),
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
        let depth = self
            .document
            .depth
            .clone()
            .ok_or("This picture's depth planes have not been found yet. Ask for them with depth_planes first.")?;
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
        self.show_depth_mask(mask);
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
    fn a_plane_outside_the_panes_fits_the_view_to_the_picture() {
        let mut canvas = super::super::CanvasState::new();
        canvas.document_size = (4000, 2000);
        canvas.surface_size = (2000, 1000);
        // One pane shows the whole picture.
        canvas.fit();
        assert_eq!(canvas.view.zoom, 0.5);
        let fitted = canvas.view;
        // A plane in the middle is in view in each of two panes too.
        canvas.fit_unless_in_view(2, [2000.0, 1000.0], [200.0, 200.0]);
        assert_eq!(canvas.view.zoom, fitted.zoom);
        // One near the left edge is not: each pane shows the middle half.
        canvas.fit_unless_in_view(2, [400.0, 900.0], [200.0, 200.0]);
        assert_eq!(canvas.view.center, [2000.0, 1000.0]);
        assert!(
            canvas.view.zoom < 0.25 && canvas.view.zoom > 0.24,
            "{}",
            canvas.view.zoom
        );
        // And then it is in view, so a second call changes nothing.
        let shown = canvas.view;
        canvas.fit_unless_in_view(2, [400.0, 900.0], [200.0, 200.0]);
        assert_eq!(canvas.view.zoom, shown.zoom);
        // With one pane the first view already showed it.
        canvas.view = fitted;
        canvas.fit_unless_in_view(1, [400.0, 900.0], [200.0, 200.0]);
        assert_eq!(canvas.view.zoom, fitted.zoom);
    }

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
