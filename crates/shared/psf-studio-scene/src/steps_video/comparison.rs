//! Steps views built directly from the picture's prepared measurements.
use super::{Document, OpenedStore, Place, RenderDocument, Rendered, ShownUpTo};
use crate::store_tiles::{BandState, Bands, StateKey};
use crate::studio_model::{flow_operations as op, StageKind, StepRecord};
use image::{Rgb, Rgb32FImage};
use seiza_draw::{draw_text, measure, Fonts, Mask};

fn defaults(doc: &Document) -> Result<Document, String> {
    let roles = doc
        .channels()
        .iter()
        .filter_map(|name| serde_json::from_value(serde_json::Value::String(name.clone())).ok())
        .collect::<Vec<_>>();
    if roles.is_empty() {
        return Err("No channel stacks for a new picture".into());
    }
    let mut fresh =
        psf_studio_core::prepare::new_document("Stacks", &roles).map_err(|e| e.to_string())?;
    // The opening view precedes the saved linear edits. A fresh recipe
    // has no prepared tool planes of its own in this store.
    let ids: Vec<_> = fresh
        .stage(StageKind::Linear)
        .steps
        .iter()
        .map(|s| s.id)
        .collect();
    for id in ids {
        fresh.set_step_enabled(id, false);
    }
    Ok(fresh)
}

pub(super) fn render(
    doc: &Document,
    shows: ShownUpTo,
    opened: &mut OpenedStore,
    options: &RenderDocument,
) -> Result<Rendered, String> {
    if shows == ShownUpTo::Stacks {
        return opened.render(&defaults(doc)?, &Place::Final.view(), &[], options);
    }
    let ShownUpTo::Step(id) = shows else {
        return Err("Choose a step to compare".into());
    };
    let (_, step) = doc.step(id).ok_or("The step to compare was removed")?;
    let bands = &opened.bands;
    let image = match step.kind.name() {
        op::COLOR_CALIBRATION => {
            let samples = bands.rgb_comparison.as_ref().ok_or(
                "Run tools again to record RGB samples before and after color calibration",
            )?;
            card("Color calibration · RGB", 320, 240, |i| samples[i])?
        }
        op::BACKGROUND => background(bands, step)?,
        _ => return Err("Choose color calibration or background extraction".into()),
    };
    let (width, height) = (image.width() as usize, image.height() as usize);
    Ok(Rendered {
        image: seiza_compose::LinearImage {
            width,
            height,
            channels: 3,
            data: image.into_raw(),
        },
        kept: [0, 0, width, height],
        gray: false,
        peak: 1.,
        not_drawn: vec![],
        awaited: vec![],
    })
}

fn background(bands: &Bands, step: &StepRecord) -> Result<Rgb32FImage, String> {
    let (band, index) = bands
        .steps
        .iter()
        .enumerate()
        .filter_map(|(i, states)| {
            states
                .iter()
                .position(|s| s.correction && s.key == StateKey::Step(step.id))
                .map(|n| (i, n))
        })
        .min_by_key(|(i, _)| bands.names[*i] != "ha")
        .ok_or("Run tools to measure the background before comparing it")?;
    let strength = crate::scene::amount(step);
    let plane = |background| {
        let mut states = vec![BandState::default(); band + 1];
        states[band] = BandState {
            state: index + 1,
            background,
            link: 0,
        };
        bands
            .quarter_in(band, &states)
            .ok_or("No samples for this background")
    };
    let a = plane(0.)?;
    let b = plane(strength)?;
    let mut finite: Vec<_> = a.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return Err("No finite background samples".into());
    }
    let n = finite.len();
    let black = *finite.select_nth_unstable_by(n / 100, f32::total_cmp).1;
    let white = *finite
        .select_nth_unstable_by(n * 99 / 100, f32::total_cmp)
        .1;
    let encode = |x: f32| {
        (((x - black) / (white - black).max(f32::EPSILON) * 20.).asinh() * 205. / 20f32.asinh()
            + 25.)
            .clamp(0., 255.) as u8
    };
    let (w, h) = bands.quarter_size();
    card(
        &format!("Background extraction · {}", bands.names[band]),
        w,
        h,
        |i| {
            let (a, b) = (encode(a[i]), encode(b[i]));
            [a, a, a, b, b, b]
        },
    )
}

fn card(
    title: &str,
    w: usize,
    h: usize,
    sample: impl Fn(usize) -> [u8; 6],
) -> Result<Rgb32FImage, String> {
    let mut image = Rgb32FImage::from_pixel(1800, 1200, Rgb([0.004, 0.007, 0.012]));
    let fonts = Fonts::load().map_err(|e| e.to_string())?;
    let mut mask = Mask::at((0, 0), 1800, 1200);
    draw_text(&mut mask, &fonts.semibold, 65., 0., (48., 136.), title);
    for (i, label) in ["Before", "After", "Absolute change ×6"].iter().enumerate() {
        let width = measure(&fonts.regular, 42., 0., label).0;
        draw_text(
            &mut mask,
            &fonts.regular,
            42.,
            0.,
            (320. + 580. * i as f64 - width / 2., 240.),
            label,
        );
    }
    let scale = (540. / w as f64).min(540. / h as f64);
    let (across, down) = ((w as f64 * scale) as usize, (h as f64 * scale) as usize);
    for y in 0..down {
        for x in 0..across {
            let v = sample((y * h / down) * w + x * w / across);
            for k in 0..3 {
                let color = std::array::from_fn(|c| {
                    let level = match k {
                        0 => v[c],
                        1 => v[c + 3],
                        _ => v[c].abs_diff(v[c + 3]).saturating_mul(6),
                    };
                    f32::from(level) / 255.
                });
                image.put_pixel(
                    (320 + 580 * k + x - across / 2) as u32,
                    (590 + y - down / 2) as u32,
                    Rgb(color),
                );
            }
        }
    }
    draw_text(
        &mut mask,
        &fonts.regular,
        40.,
        0.,
        (48., 872.),
        "Same stretch in both views. Brighter pixels on the right changed more.",
    );
    mask.composite_display(&mut image, Rgb([240, 245, 255]), 1.);
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::color::StackColorRole::{Blue, Green, Ha, Oiii, Red, Sii};

    #[test]
    fn opening_view_uses_the_new_picture_recipe() {
        let mut doc =
            psf_studio_core::prepare::new_document("test", &[Red, Green, Blue, Ha, Oiii, Sii])
                .unwrap();
        let original = doc.recipe.clone();
        doc.recipe = Some("custom".to_string());
        let restored = defaults(&doc).unwrap();
        assert_eq!(restored.recipe, original);
        assert!(restored
            .stage(StageKind::Linear)
            .steps
            .iter()
            .all(|step| !step.enabled));
        assert_eq!(doc.recipe.as_deref(), Some("custom"));
    }

    #[test]
    fn difference_uses_both_signs_and_leaves_unchanged_channels_black() {
        let image = card("Test", 1, 1, |_| [30, 40, 50, 50, 20, 50]).unwrap();
        let [r, g, b] = image.get_pixel(1480, 590).0;
        assert_eq!(r, g);
        assert_eq!(b, 0.);
        assert!((r - (120f32 / 255.)).abs() < 1e-6);
    }
}
