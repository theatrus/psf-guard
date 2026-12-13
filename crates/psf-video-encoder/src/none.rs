//! A computer with no encoder this crate can use: Linux, where a video is
//! written through ffmpeg.

use crate::planes::Planes;
use crate::{Error, Result, Settings};
use std::path::Path;

pub(crate) const NAME: Option<&str> = None;
pub(crate) const EXTENSIONS: &[&str] = &["mp4"];

fn none() -> Error {
    Error::Unavailable(
        "this computer has no video encoder of its own that PSF Studio can use".into(),
    )
}

pub(crate) fn check(_settings: &Settings) -> Result<()> {
    Err(none())
}

pub(crate) struct Writer;

impl Writer {
    pub fn start(_output: &Path, _settings: &Settings) -> Result<Self> {
        Err(none())
    }

    pub fn push(&mut self, _index: u64, _fill: &mut dyn FnMut(Planes<'_>)) -> Result<()> {
        Err(none())
    }

    pub fn finish(self) -> Result<()> {
        Err(none())
    }

    pub fn cancel(self) {}
}
