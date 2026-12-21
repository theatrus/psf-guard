//! What a star removal takes out of an image besides its stars, when its
//! step keeps those parts apart: the bright stars' halos, the stars'
//! diffraction spikes and the galaxies ([`Made::PARTS`]).
//!
//! Each part is an image the size of the one the tool was given. The
//! starless image, the stars and the parts add back to that image. A tool
//! that gives no parts, or a step that asks for none, has an empty
//! [`StarParts`], and its stars are then the whole of what left the image.

use seiza_stacking::LinearImage;

use crate::studio::Made;

/// The parts a star removal kept apart from the stars, each with its kind,
/// in the order of [`Made::PARTS`]. A kind is listed once at most.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StarParts(Vec<(Made, LinearImage)>);

impl StarParts {
    /// Whether the removal kept nothing apart from the stars.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds a part, in place of one of the same kind. A kind that is not
    /// one of [`Made::PARTS`] is refused: the stars and a line travel by
    /// their own ways.
    pub fn set(&mut self, made: Made, image: LinearImage) -> Result<(), String> {
        let Some(rank) = Made::PARTS.iter().position(|part| *part == made) else {
            return Err(format!(
                "{} is not a part a star removal keeps apart from the stars",
                made.word()
            ));
        };
        self.0.retain(|(kind, _)| *kind != made);
        let at = self
            .0
            .iter()
            .position(|(kind, _)| Made::PARTS.iter().position(|part| part == kind) > Some(rank))
            .unwrap_or(self.0.len());
        self.0.insert(at, (made, image));
        Ok(())
    }

    /// The part of one kind, when the removal kept it apart.
    pub fn get(&self, made: Made) -> Option<&LinearImage> {
        self.0
            .iter()
            .find(|(kind, _)| *kind == made)
            .map(|(_, image)| image)
    }

    /// The kinds kept apart, in order.
    pub fn kinds(&self) -> Vec<Made> {
        self.0.iter().map(|(kind, _)| *kind).collect()
    }

    /// Each part with its kind.
    pub fn iter(&self) -> impl Iterator<Item = (Made, &LinearImage)> {
        self.0.iter().map(|(kind, image)| (*kind, image))
    }

    /// Each part with its kind, to change in place.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Made, &mut LinearImage)> {
        self.0.iter_mut().map(|(kind, image)| (*kind, image))
    }

    /// Each part with its kind, taken out of the list.
    pub fn into_parts(self) -> Vec<(Made, LinearImage)> {
        self.0
    }

    /// The parts with each image changed by `change`, which is given the
    /// part's kind. The first failure ends it.
    pub fn try_map<E>(
        self,
        mut change: impl FnMut(Made, LinearImage) -> Result<LinearImage, E>,
    ) -> Result<Self, E> {
        self.0
            .into_iter()
            .map(|(kind, image)| Ok((kind, change(kind, image)?)))
            .collect::<Result<Vec<_>, E>>()
            .map(Self)
    }

    /// These parts, each joined with the part of the same kind in `other`
    /// by `join`. A part `other` lacks stays as it is.
    pub fn try_zip<E>(
        self,
        other: &Self,
        mut join: impl FnMut(&LinearImage, &LinearImage) -> Result<LinearImage, E>,
    ) -> Result<Self, E> {
        self.try_map(|kind, image| match other.get(kind) {
            Some(theirs) => join(&image, theirs),
            None => Ok(image),
        })
    }
}

/// The file name a part is kept under beside a step's result: `halos.fits`.
pub fn part_file_name(made: Made) -> String {
    format!("{}.fits", made.word())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(value: f32) -> LinearImage {
        LinearImage::new(2, 1, 1, vec![value; 2]).unwrap()
    }

    #[test]
    fn parts_are_listed_once_and_in_order() {
        let mut parts = StarParts::default();
        assert!(parts.is_empty());
        parts.set(Made::Galaxies, image(3.0)).unwrap();
        parts.set(Made::Halos, image(1.0)).unwrap();
        parts.set(Made::Spikes, image(2.0)).unwrap();
        parts.set(Made::Halos, image(4.0)).unwrap();
        assert_eq!(parts.kinds(), [Made::Halos, Made::Spikes, Made::Galaxies]);
        assert_eq!(parts.get(Made::Halos).unwrap().data, [4.0, 4.0]);
        // The stars are no part.
        assert!(parts.set(Made::Stars, image(0.0)).is_err());
        assert_eq!(part_file_name(Made::Spikes), "spikes.fits");
    }

    #[test]
    fn parts_change_together() {
        let mut parts = StarParts::default();
        parts.set(Made::Halos, image(1.0)).unwrap();
        parts.set(Made::Spikes, image(2.0)).unwrap();
        let mut other = StarParts::default();
        other.set(Made::Spikes, image(4.0)).unwrap();
        let joined = parts
            .try_zip(&other, |ours, theirs| {
                let data = ours
                    .data
                    .iter()
                    .zip(&theirs.data)
                    .map(|(a, b)| a + b)
                    .collect();
                LinearImage::new(2, 1, 1, data).map_err(|error| error.to_string())
            })
            .unwrap();
        assert_eq!(joined.get(Made::Halos).unwrap().data, [1.0, 1.0]);
        assert_eq!(joined.get(Made::Spikes).unwrap().data, [6.0, 6.0]);
        let doubled = joined
            .try_map(|_, mut image| {
                image.data.iter_mut().for_each(|sample| *sample *= 2.0);
                Ok::<_, String>(image)
            })
            .unwrap();
        assert_eq!(doubled.get(Made::Halos).unwrap().data, [2.0, 2.0]);
    }
}
