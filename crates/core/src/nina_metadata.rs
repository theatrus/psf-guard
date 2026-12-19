//! Values read from the metadata JSON that N.I.N.A.'s Target Scheduler
//! stores with each acquired image.

/// Extract the FITS basename from an acquiredimage metadata JSON blob.
pub fn filename_from_metadata(metadata_json: &str) -> Option<String> {
    let metadata: serde_json::Value = serde_json::from_str(metadata_json).ok()?;
    filename_from_value(&metadata)
}

/// The FITS basename from parsed acquiredimage metadata.
pub fn filename_from_value(metadata: &serde_json::Value) -> Option<String> {
    let filename = metadata["FileName"].as_str()?;
    filename
        .split(&['\\', '/'][..])
        .next_back()
        .map(|s| s.to_string())
}

/// The sky angle the rotator reported, from N.I.N.A.'s `RotatorPosition`.
/// None when no rotator was connected: N.I.N.A. then writes the lowest
/// double as the mechanical position, and its sky angle means nothing.
pub fn rotator_position_from_metadata(metadata_json: &str) -> Option<f64> {
    let metadata = serde_json::from_str::<serde_json::Value>(metadata_json).ok()?;
    if let Some(mechanical) = metadata.get("RotatorMechanicalPosition")
        && !mechanical
            .as_f64()
            .is_some_and(|degrees| degrees.is_finite() && degrees > -1e300)
    {
        return None;
    }
    metadata
        .get("RotatorPosition")?
        .as_f64()
        .filter(|degrees| degrees.is_finite())
}
