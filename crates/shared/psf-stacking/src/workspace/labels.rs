//! Corrections for a local stack. The source files and catalog stay unchanged.
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterCorrection {
    pub input: PathBuf,
    pub from: String,
    pub to: String,
}

/// The first solved frame of a panel anchors its name across rescans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PanelCenter {
    ra: f64,
    dec: f64,
    field: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedPanels {
    panels: Vec<PanelCenter>,
    // Each key includes both the source and star catalog fingerprints.
    centers: BTreeMap<String, PanelCenter>,
}

impl PanelCenter {
    fn of(frame: &Canvas) -> Self {
        let (ra, dec) = frame.wcs().pixel_to_world(
            (f64::from(frame.width) - 1.) / 2.,
            (f64::from(frame.height) - 1.) / 2.,
        );
        Self {
            ra,
            dec,
            field: frame.scale_arcsec() * f64::from(frame.width.min(frame.height)) / 3600.,
        }
    }

    fn assign(&self, panels: &mut Vec<Self>) -> usize {
        let point = direction(self.ra, self.dec);
        for (index, panel) in panels.iter().enumerate() {
            let other = direction(panel.ra, panel.dec);
            let cos: f64 = point.iter().zip(other).map(|(a, b)| a * b).sum();
            if cos.clamp(-1., 1.).acos().to_degrees() < PANELS_APART * self.field.min(panel.field) {
                return index + 1;
            }
        }
        panels.push(self.clone());
        panels.len()
    }
}

impl Scan {
    /// Only offer corrections for raw FITS lights. The same filter has to
    /// reach the master's compatibility check when Seiza reopens each light.
    pub fn correctable(&self, input: usize) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        if !self.stacked_lights {
            for light in &self.lights {
                if self.found_in.get(&light.path) == Some(&input)
                    && seiza_image_io::Format::from_path(&light.path)
                        == Some(seiza_image_io::Format::Fits)
                    && let Some(filter) = filter_name(light)
                {
                    *counts.entry(filter).or_default() += 1;
                }
            }
        }
        counts
    }

    /// The preview needs metadata only. A build also needs the corrected
    /// file when the stacker reads pixels and checks the flat's signature.
    pub fn correct_filters(
        &mut self,
        inputs: &[PathBuf],
        corrections: &[FilterCorrection],
        root: Option<&Path>,
        stop: &Stop,
    ) -> Result<(), String> {
        if self.stacked_lights || corrections.is_empty() {
            return Ok(());
        }
        for light in &mut self.lights {
            if stop.requested() {
                return Err(STOPPED.into());
            }
            let Some(input) = self.found_in.get(&light.path).and_then(|i| inputs.get(*i)) else {
                continue;
            };
            let Some(filter) = filter_name(light) else {
                continue;
            };
            let Some(change) = corrections
                .iter()
                .find(|change| &change.input == input && filter == change.from)
            else {
                continue;
            };
            if seiza_image_io::Format::from_path(&light.path) != Some(seiza_image_io::Format::Fits)
            {
                continue;
            }
            if let Some(root) = root {
                light.path = corrected_copy(&light.path, root, &change.to).map_err(|error| {
                    format!(
                        "Could not correct the filter for {}: {error:#}",
                        light.path.display()
                    )
                })?;
            }
            light.filter = Some(change.to.clone());
        }
        Ok(())
    }

    /// Sort raw lights by verified sky position. Unsolved lights stay out of
    /// the stack, even if a header supplies a plausible position.
    pub fn solve_panels(
        &mut self,
        grouping: &mut SolvedPanels,
        catalogs: Option<&Path>,
        stop: &Stop,
        mut progress: impl FnMut(usize, usize),
    ) -> Vec<PathBuf> {
        let total = self.lights.len();
        let mut missed = Vec::new();
        let catalog = seiza::data_paths::star_data(catalogs)
            .ok()
            .map(|path| source_fingerprint(&path));
        let previous = std::mem::take(&mut grouping.centers);
        let mut done = 0;
        progress(done, total);
        self.lights.retain_mut(|light| {
            if stop.requested() {
                return false;
            }
            let key = format!(
                "{}:{}",
                catalog.as_deref().unwrap_or_default(),
                source_fingerprint(&light.path)
            );
            let center = previous.get(&key).cloned().or_else(|| {
                let solved = solved_light(&[light], &[], catalogs)?;
                Some(PanelCenter::of(&solved.frame))
            });
            done += 1;
            progress(done, total);
            let Some(center) = center else {
                missed.push(light.path.clone());
                return false;
            };
            grouping.centers.insert(key, center.clone());
            light.object = Some(format!("Panel {}", center.assign(&mut grouping.panels)));
            light.ra_deg = Some(center.ra);
            light.dec_deg = Some(center.dec);
            if let (Some(w), Some(h)) = (light.width, light.height) {
                light.image_scale_arcsec = Some(center.field * 3600. / w.min(h) as f64);
            }
            true
        });
        missed
    }
}

fn corrected_copy(source: &Path, root: &Path, filter: &str) -> anyhow::Result<PathBuf> {
    let folder = root.join(".corrected-lights");
    std::fs::create_dir_all(&folder)?;
    let key = source_fingerprint(source);
    let path = folder.join(format!(
        "{}.fits",
        hex(&Sha256::digest(format!("{key}:{filter}")))
    ));
    if path.exists() {
        let meta = crate::frame_headers::read_frame_meta(&path);
        anyhow::ensure!(
            meta.filter.as_deref() == Some(filter)
                && path.metadata()?.len() >= source.metadata()?.len(),
            "the working copy is damaged. Remove {} and try again",
            path.display()
        );
    } else {
        let mut temp = tempfile::NamedTempFile::new_in(&folder)?;
        let mut original = std::fs::File::open(source)?;
        std::io::copy(&mut original, temp.as_file_mut())?;
        anyhow::ensure!(
            source_fingerprint(source) == key,
            "the source changed while copying"
        );
        seiza_fits::update_header_in_place(
            temp.path(),
            "FILTER",
            &seiza_fits::HeaderValue::String(filter.into()),
            None,
        )?;
        let meta = crate::frame_headers::read_frame_meta_named(temp.path(), &path);
        anyhow::ensure!(
            meta.filter.as_deref() == Some(filter),
            "could not verify the new FILTER card"
        );
        temp.persist_noclobber(&path)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solved_positions_cross_zero_and_keep_panel_numbers_on_update() {
        let center = |ra| PanelCenter {
            ra,
            dec: 0.,
            field: 1.,
        };
        let mut panels = Vec::new();
        assert_eq!(center(359.95).assign(&mut panels), 1);
        assert_eq!(center(0.64).assign(&mut panels), 2);
        assert_eq!(center(0.05).assign(&mut panels), 1);
        let mut restored = serde_json::from_str(&serde_json::to_string(&panels).unwrap()).unwrap();
        assert_eq!(center(0.63).assign(&mut restored), 2);
        assert_eq!(center(1.42).assign(&mut restored), 3);
    }
}

#[test]
#[ignore = "requires local star catalog and real light frames"]
fn verify_real_panel() {
    let folder = PathBuf::from(std::env::var_os("TEST_LIGHTS").unwrap());
    let stars = PathBuf::from(std::env::var_os("TEST_STARS").unwrap());
    let mut scan = scan(&[folder], &Stop::new(), &mut |_, _| {});
    assert!(scan.lights.len() >= 2);
    scan.lights.truncate(2);
    scan.lights[0].object = None;
    scan.lights[1].object = Some("Wrong panel".into());
    let missed = scan.solve_panels(
        &mut SolvedPanels::default(),
        Some(&stars),
        &Stop::new(),
        |_, _| {},
    );
    assert!(missed.is_empty(), "{missed:?}");
    assert_eq!(scan.targets().len(), 1);
    assert_eq!(scan.targets()[0].frames(), 2);
}
