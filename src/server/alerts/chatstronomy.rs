//! The Chatstronomy Hub as an alerts destination.
//!
//! PSF Guard pairs with the Hub like a pier camera: the owner adds PSF Guard
//! under Observatory devices on the Hub, gets a one-time code, and enters it
//! here. The Hub returns a device credential, kept in the registry with the
//! destination and never sent to the browser. Each alert then goes to the
//! Hub's `/v1/devices/alerts` with the N.I.N.A. profile of the rig it is
//! about, and the Hub posts it in that telescope's Discord channels.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::deliver::Delivery;
use super::{Alert, Destination};
use crate::models::AcquiredImage;
use crate::server::database_context::DatabaseContext;

/// The Hub's device protocol version.
const PROTOCOL_VERSION: u32 = 1;
/// The Hub accepts a JPEG of at most 512 KiB.
const MAX_JPEG: usize = 512 * 1024;
/// Names the alert IDs PSF Guard derives from an alert's content, so an
/// alert sent again unchanged keeps its ID and posts once.
const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x5c1e_7a4d_2f0b_4e8a_9d3c_61b2_a7f4_e019);

/// A destination's pairing with a Hub.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Pairing {
    /// This PSF Guard's ID on the Hub, kept from pairing to pairing.
    pub installation_id: Uuid,
    /// The device credential the Hub returned.
    pub credential: String,
    pub device_id: i64,
}

// The credential stays out of logs.
impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing")
            .field("installation_id", &self.installation_id)
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

fn endpoint(hub: &url::Url, path: &str) -> Result<url::Url, String> {
    let mut base = hub.clone();
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    base.set_query(None);
    base.join(path)
        .map_err(|_| "the Hub address cannot take this request".to_owned())
}

/// Exchange a one-time `code` from the Hub for a device credential.
pub(super) async fn pair(
    client: &reqwest::Client,
    destination: &Destination,
    code: &str,
    installation_id: Uuid,
) -> Result<Pairing, String> {
    let hub = destination.check_url()?;
    let code = code.trim();
    if !code.starts_with("csdp_") {
        return Err("enter the pairing code from the Hub. It starts with csdp_.".into());
    }
    let response = client
        .post(endpoint(&hub, "v1/devices/pair")?)
        .json(&serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "kind": "psf_guard",
            "installation_id": installation_id,
            "pairing_token": code,
        }))
        .send()
        .await
        .map_err(|error| super::deliver::request_error(&error))?;
    match response.status().as_u16() {
        200 => {}
        401 => {
            return Err(
                "the Hub did not accept the code. A code works once, for one hour, \
                 and only for a PSF Guard device. Get a new code on the Hub."
                    .into(),
            );
        }
        400 => return Err("this Hub does not support PSF Guard yet".into()),
        429 => return Err("too many pairing attempts. Wait a minute and try again.".into()),
        status => return Err(format!("the Hub answered {status}")),
    }
    #[derive(Deserialize)]
    struct Paired {
        device_id: i64,
        credential: String,
    }
    let paired: Paired = response
        .json()
        .await
        .map_err(|_| "the Hub's answer could not be read".to_owned())?;
    Ok(Pairing {
        installation_id,
        credential: paired.credential,
        device_id: paired.device_id,
    })
}

/// The alert as the Hub takes it. The ID is derived from everything else,
/// so the same alert sent again is recognized and posted once.
pub(super) fn hub_alert(alert: &Alert, jpeg: Option<&[u8]>) -> serde_json::Value {
    use base64::Engine;
    let mut body = serde_json::json!({
        "protocol_version": PROTOCOL_VERSION,
        "kind": hub_kind(alert.event),
        "occurred_at": alert.at,
        "title": clip(&alert.title, 200),
        "message": clip(&alert.message, 2000),
        "profile_id": alert.profile_id,
        "link": alert.link,
        "jpeg_base64": jpeg.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
    });
    let id = Uuid::new_v5(&EVENT_NAMESPACE, body.to_string().as_bytes());
    body["event_id"] = serde_json::json!(id);
    body
}

/// The Hub's kind for an alert: its own for the alerts the Hub lists, and
/// `message` for any other, which the Hub posts like the rest. A new alert
/// therefore needs no Hub release.
fn hub_kind(event: &str) -> &str {
    match event {
        "frames_turning_bad" | "goal_reached" | "stacks_refreshed" | "test" => event,
        _ => "message",
    }
}

fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Send `alert` to a paired Hub.
pub(super) async fn send(
    client: &reqwest::Client,
    destination: &Destination,
    hub: url::Url,
    alert: &Alert,
    jpeg: Option<&[u8]>,
) -> Delivery {
    let result = |sent: bool, status: Option<u16>, error: Option<String>| Delivery {
        destination: destination.name.clone(),
        sent,
        status,
        error,
    };
    let Some(pairing) = &destination.pairing else {
        return result(
            false,
            None,
            Some("not paired. Enter a pairing code from the Hub.".into()),
        );
    };
    let url = match endpoint(&hub, "v1/devices/alerts") {
        Ok(url) => url,
        Err(error) => return result(false, None, Some(error)),
    };
    let response = client
        .post(url)
        .bearer_auth(&pairing.credential)
        .header("x-installation-id", pairing.installation_id.to_string())
        .json(&hub_alert(alert, jpeg))
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => return result(false, None, Some(super::deliver::request_error(&error))),
    };
    let status = response.status().as_u16();
    if status == 401 {
        return result(
            false,
            Some(status),
            Some(
                "the Hub no longer accepts this pairing. Get a new code on the Hub and pair again."
                    .into(),
            ),
        );
    }
    if !response.status().is_success() {
        return result(
            false,
            Some(status),
            Some(format!("the Hub answered {status}")),
        );
    }
    #[derive(Deserialize)]
    struct Answer {
        status: String,
    }
    let answer = response.json::<Answer>().await.map(|answer| answer.status);
    match answer.as_deref() {
        Ok("delivered") => result(true, Some(status), None),
        Ok("no_destinations") => result(
            false,
            Some(status),
            Some(
                "the Hub found no channel for this alert. Attach PSF Guard to the server where \
                 the telescope posts, or pick a channel for PSF Guard in Discord delivery."
                    .into(),
            ),
        ),
        Ok("retry" | "rate_limited") => result(
            false,
            Some(status),
            Some("the Hub could not post it yet. PSF Guard tries again at its next check.".into()),
        ),
        Ok(other) => result(
            false,
            Some(status),
            Some(format!("the Hub refused it ({other})")),
        ),
        Err(_) => result(
            false,
            Some(status),
            Some("the Hub's answer could not be read".into()),
        ),
    }
}

/// The cached screen preview of `image`, when PSF Guard has rendered one.
/// Nothing is rendered for an alert.
pub(super) fn cached_preview(ctx: &DatabaseContext, image: &AcquiredImage) -> Option<PathBuf> {
    use crate::preview_format::{PreviewEncoding, PreviewFormat};
    use crate::server::handlers;
    use crate::server::preview_pregeneration::{MIDTONE, SHADOW};

    let file_only = serde_json::from_str::<serde_json::Value>(&image.metadata)
        .ok()?
        .get("FileName")?
        .as_str()?
        .rsplit(['\\', '/'])
        .next()?
        .to_owned();
    let revision = handlers::rendered_artifact_mapping_revision(ctx, image).ok()?;
    let cache = ctx.cache();
    for color in [false, true] {
        let key = handlers::preview_cache_key(
            image,
            &file_only,
            handlers::PreviewLook {
                size: "screen",
                stretch: true,
                midtone: MIDTONE,
                shadow: SHADOW,
                color,
            },
            revision.as_deref(),
        );
        for format in [PreviewFormat::Jpeg, PreviewFormat::Png] {
            let encoding = PreviewEncoding {
                format,
                ..PreviewEncoding::default()
            };
            let path = cache.get_cached_path("previews", &key, encoding.extension());
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// A cached preview as a JPEG small enough for the Hub. `None` when it
/// cannot be read or made small enough.
pub(super) fn preview_jpeg(path: &Path) -> Option<Vec<u8>> {
    let picture = image::open(path).ok()?;
    for (side, quality) in [(1280, 82), (960, 75), (640, 70)] {
        let scaled = picture.thumbnail(side, side).to_rgb8();
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut bytes), quality)
            .encode_image(&scaled)
            .ok()?;
        if bytes.len() <= MAX_JPEG {
            return Some(bytes);
        }
    }
    None
}

#[cfg(test)]
mod tests;
