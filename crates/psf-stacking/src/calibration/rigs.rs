//! The rigs that calibration frames belong to: listing them, and recording
//! the rig a light was shot with.

use super::night;
use super::schema::{ensure_schema, schema_exists};
use crate::frame_headers::FrameMeta;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// One rig of a catalog, for choosing which rig's calibration settings to
/// tune.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RigListing {
    pub rig_uuid: String,
    pub name: String,
    /// The camera its frames name, which an overscan setting is stored
    /// with.
    pub camera: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub binning_x: Option<i64>,
    pub binning_y: Option<i64>,
    /// Calibration frames the catalog holds from it.
    pub frames: usize,
}

/// Every rig a catalog has recorded, from its calibration frames and the
/// lights it imported, by name. Empty for a catalog that has recorded none.
pub fn rig_listing(conn: &Connection) -> Result<Vec<RigListing>> {
    if !schema_exists(conn) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT r.rig_uuid, r.name, r.width, r.height, r.binning_x, r.binning_y, COUNT(f.id),
                r.camera
         FROM psf_guard_rig r
         LEFT JOIN psf_guard_calibration_frame f ON f.rig_uuid = r.rig_uuid
         GROUP BY r.rig_uuid
         ORDER BY r.name COLLATE NOCASE, r.rig_uuid",
    )?;
    let rigs = statement
        .query_map([], |row| {
            Ok(RigListing {
                rig_uuid: row.get(0)?,
                name: row.get(1)?,
                width: row.get(2)?,
                height: row.get(3)?,
                binning_x: row.get(4)?,
                binning_y: row.get(5)?,
                frames: row.get::<_, i64>(6)? as usize,
                camera: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rigs)
}

/// A rig this catalog has seen, as its frames named it.
#[derive(Debug, Clone)]
pub struct KnownRig {
    pub name: String,
    pub telescope: Option<String>,
    pub camera: Option<String>,
}

/// Every rig recorded in the catalog, from calibration frames and from the
/// lights it has accepted. Empty for a catalog that has recorded none.
pub fn known_rigs(conn: &Connection) -> Result<Vec<KnownRig>> {
    if !schema_exists(conn) {
        return Ok(Vec::new());
    }
    let mut statement =
        conn.prepare("SELECT name, telescope, camera FROM psf_guard_rig ORDER BY name")?;
    let rigs = statement
        .query_map([], |row| {
            Ok(KnownRig {
                name: row.get(0)?,
                telescope: row.get(1)?,
                camera: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rigs)
}

impl KnownRig {
    /// Whether a frame names this rig. The telescope decides: the same
    /// scope under a new camera, or a camera whose driver spells its name
    /// differently from one season to the next, is still this rig. The
    /// camera decides only when one side never named a telescope. A field
    /// neither side carries cannot disagree.
    pub fn admits(&self, frame: &FrameMeta) -> bool {
        let same = |known: &str, seen: &str| known.trim().eq_ignore_ascii_case(seen.trim());
        match (&self.telescope, &frame.telescope) {
            (Some(known), Some(seen)) => same(known, seen),
            _ => match (&self.camera, &frame.camera) {
                (Some(known), Some(seen)) => same(known, seen),
                _ => true,
            },
        }
    }
}

/// How a frame names its rig, for a message: "SpaceCat61 · ZWO ASI2600MM Pro".
pub fn rig_label(frame: &FrameMeta) -> String {
    match (&frame.telescope, &frame.camera) {
        (Some(telescope), Some(camera)) => format!("{telescope} · {camera}"),
        (Some(telescope), None) => telescope.clone(),
        (None, Some(camera)) => camera.clone(),
        (None, None) => "an unnamed rig".into(),
    }
}

/// Record the rig a light was shot with, so a later import can tell a
/// stranger's frame from this catalog's own.
pub fn note_light_rig(tx: &Connection, profile_id: Option<&str>, frame: &FrameMeta) -> Result<()> {
    ensure_schema(tx)?;
    let signature = rig_signature(profile_id, frame);
    ensure_rig(
        tx,
        &signature,
        profile_id,
        frame,
        chrono::Utc::now().timestamp(),
    )?;
    Ok(())
}

pub(super) fn ensure_rig(
    conn: &Connection,
    signature: &str,
    profile_id: Option<&str>,
    frame: &FrameMeta,
    now: i64,
) -> Result<String> {
    if let Some(uuid) = conn
        .query_row(
            "SELECT rig_uuid FROM psf_guard_rig WHERE signature = ?1",
            [signature],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        conn.execute(
            "UPDATE psf_guard_rig
             SET updated_at = ?2, profile_id = COALESCE(profile_id, ?3)
             WHERE rig_uuid = ?1",
            params![uuid, now, profile_id],
        )?;
        ensure_rig_binding(conn, &uuid, profile_id, now)?;
        night::record_site(conn, &uuid, frame)?;
        return Ok(uuid);
    }
    let rig_uuid = stable_uuid(signature);
    let name = match (&frame.telescope, &frame.camera) {
        (Some(telescope), Some(camera)) => format!("{telescope} · {camera}"),
        (Some(telescope), None) => telescope.clone(),
        (None, Some(camera)) => camera.clone(),
        (None, None) => "Unidentified rig".into(),
    };
    conn.execute(
        "INSERT INTO psf_guard_rig (
            rig_uuid, signature, name, profile_id, telescope, camera,
            width, height, binning_x, binning_y, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            rig_uuid,
            signature,
            name,
            profile_id,
            frame.telescope,
            frame.camera,
            frame.width,
            frame.height,
            frame.binning_x,
            frame.binning_y,
            now,
        ],
    )?;
    ensure_rig_binding(conn, &rig_uuid, profile_id, now)?;
    night::record_site(conn, &rig_uuid, frame)?;
    Ok(rig_uuid)
}

fn ensure_rig_binding(
    conn: &Connection,
    rig_uuid: &str,
    profile_id: Option<&str>,
    now: i64,
) -> Result<()> {
    let Some(profile_id) = profile_id.filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    let binding_uuid = stable_uuid(&format!("{rig_uuid}\u{1f}{profile_id}"));
    conn.execute(
        "INSERT INTO psf_guard_rig_binding
            (binding_uuid, rig_uuid, profile_id, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(rig_uuid, profile_id) DO NOTHING",
        params![binding_uuid, rig_uuid, profile_id, now],
    )?;
    Ok(())
}

pub(super) fn rig_signature(_profile_id: Option<&str>, frame: &FrameMeta) -> String {
    [
        frame.telescope.clone().unwrap_or_default(),
        frame.camera.clone().unwrap_or_default(),
        frame.width.unwrap_or_default().to_string(),
        frame.height.unwrap_or_default().to_string(),
        frame.binning_x.unwrap_or(1).to_string(),
        frame
            .binning_y
            .unwrap_or(frame.binning_x.unwrap_or(1))
            .to_string(),
    ]
    .join("\u{1f}")
    .to_ascii_lowercase()
}

pub(super) fn stable_uuid(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}
