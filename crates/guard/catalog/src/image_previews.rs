//! How the server encodes image previews, which ones background
//! pre-generation makes ahead of a visit, and the queue that makes them
//! when a page asks.

use std::sync::RwLock;
use std::time::Duration;

use anyhow::Context;

/// Configuration for background image pre-generation
#[derive(Debug, Clone)]
pub struct PregenerationConfig {
    pub screen_enabled: bool,
    pub large_enabled: bool,
    pub original_enabled: bool,
    pub annotated_enabled: bool,
    pub cache_expiry: Duration,
}

impl Default for PregenerationConfig {
    fn default() -> Self {
        Self {
            screen_enabled: false,
            large_enabled: false,
            original_enabled: false,
            annotated_enabled: false,
            cache_expiry: Duration::from_secs(86400 * 365), // 1 year default
        }
    }
}

impl PregenerationConfig {
    /// Create configuration from server command arguments
    pub fn from_server_args(
        pregenerate_screen: bool,
        pregenerate_large: bool,
        pregenerate_original: bool,
        pregenerate_annotated: bool,
        pregenerate_all: bool,
        cache_expiry_str: &str,
    ) -> anyhow::Result<Self> {
        // Parse cache expiry using humantime
        let cache_expiry = humantime::parse_duration(cache_expiry_str)
            .with_context(|| format!("Invalid cache expiry format '{}'", cache_expiry_str))?;

        // If pregenerate_all is true, enable all types
        let (screen, large, original, annotated) = if pregenerate_all {
            (true, true, true, true)
        } else {
            (
                pregenerate_screen,
                pregenerate_large,
                pregenerate_original,
                pregenerate_annotated,
            )
        };

        Ok(Self {
            screen_enabled: screen,
            large_enabled: large,
            original_enabled: original,
            annotated_enabled: annotated,
            cache_expiry,
        })
    }

    /// Create from config module's PregenerationConfig
    pub fn from_config(config: Option<&psf_guard_core::config::PregenerationConfig>) -> Self {
        if let Some(cfg) = config {
            Self {
                screen_enabled: cfg.enabled.unwrap_or(false) && cfg.screen.unwrap_or(true),
                large_enabled: cfg.enabled.unwrap_or(false) && cfg.large.unwrap_or(false),
                original_enabled: false,  // Not supported in config yet
                annotated_enabled: false, // Not supported in config yet
                cache_expiry: Duration::from_secs(86400 * 365), // 1 year default
            }
        } else {
            Self::default()
        }
    }

    /// Check if any pre-generation is enabled
    pub fn is_enabled(&self) -> bool {
        self.screen_enabled || self.large_enabled || self.original_enabled || self.annotated_enabled
    }

    /// Get list of enabled formats for logging
    pub fn enabled_formats(&self) -> Vec<&'static str> {
        let mut formats = Vec::new();
        if self.screen_enabled {
            formats.push("screen");
        }
        if self.large_enabled {
            formats.push("large");
        }
        if self.original_enabled {
            formats.push("original");
        }
        if self.annotated_enabled {
            formats.push("annotated");
        }
        formats
    }
}

/// How the server encodes and warms image previews, and the queue that
/// makes them when a page asks.
pub struct ImagePreviews {
    /// How generated previews are encoded. PNG unless the TOML `[server]`
    /// section asks for JPEG.
    encoding: RwLock<psf_guard_core::preview_format::PreviewEncoding>,
    /// Whether previews default to colour when a request does not say. Also
    /// decides which rendition background pre-generation warms, so the warmed
    /// cache and the default view stay the same artifact.
    color_default: RwLock<bool>,
    /// Which previews background pre-generation makes ahead of a visit.
    pub pregeneration: PregenerationConfig,
    /// Bounded, interactive-priority queue for on-demand preview and
    /// annotated PNG generation (see `preview_queue`). Process-global, so
    /// total concurrent generation is bounded however many databases are
    /// loaded.
    pub queue: crate::preview_queue::PreviewQueue,
}

impl ImagePreviews {
    pub fn new(pregeneration: PregenerationConfig) -> Self {
        Self {
            encoding: RwLock::new(psf_guard_core::preview_format::PreviewEncoding::default()),
            color_default: RwLock::new(true),
            pregeneration,
            queue: crate::preview_queue::PreviewQueue::default(),
        }
    }

    /// Set how generated previews are encoded (from the TOML `[server]`
    /// config).
    pub fn set_encoding(&self, encoding: psf_guard_core::preview_format::PreviewEncoding) {
        *self.encoding.write().unwrap() = encoding;
    }

    /// How new previews will be encoded. Artifacts already cached keep the
    /// format they were written in — see `PreviewFormat::of_path`.
    pub fn encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding {
        *self.encoding.read().unwrap()
    }

    pub fn set_color_default(&self, color: bool) {
        *self.color_default.write().unwrap() = color;
    }

    /// Whether a request that says nothing about colour gets it.
    pub fn color_default(&self) -> bool {
        *self.color_default.read().unwrap()
    }
}

/// The server that makes image previews: its preview settings and queue.
pub trait PreviewHost: crate::host::CatalogHost {
    /// The preview encoding, the colour default, the pre-generation
    /// settings and the preview queue.
    fn image_previews(&self) -> &ImagePreviews;
}
