//! The processing steps a stack's linear image can go through before its
//! stretch, by category and provider.
//!
//! A category is what a step does: extract the background, sharpen, reduce
//! noise, remove stars. A provider is what does it: GraXpert, an RC-Astro
//! tool, or one of Seiza's models. A chain runs the categories in a fixed order with at most one provider in
//! each, so a new model is one more provider here and no new flow: the
//! chain's cache, PSF Guard's worker tasks and capabilities answer, and PSF
//! Studio's tool list all read this list.

use serde::{Deserialize, Serialize};

/// What a step does. The order here is the order a chain runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ProcessingCategory"))]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Taking the sky's background out: first, so every later tool works
    /// on a level sky.
    Background,
    Sharpen,
    Denoise,
    StarRemoval,
}

impl Category {
    pub const ALL: [Category; 4] = [
        Self::Background,
        Self::Sharpen,
        Self::Denoise,
        Self::StarRemoval,
    ];

    /// The category as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "Background extraction",
            Self::Sharpen => "Sharpening",
            Self::Denoise => "Noise reduction",
            Self::StarRemoval => "Star removal",
        }
    }
}

/// What runs a provider's steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// RC-Astro's standalone `rc-astro` CLI; the provider's key is the
    /// subcommand.
    RcAstro,
    /// Seiza's noise model, through ONNX Runtime.
    SeizaNoiseModel,
    /// Seiza's sharpen model, through ONNX Runtime.
    SeizaSharpenModel,
    /// Seiza's star removal model, through ONNX Runtime.
    SeizaStarlessModel,
    /// GraXpert's command line: see [`super::graxpert`].
    GraXpert,
}

/// One provider of one category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// The provider's key in a stored step, an offer and a task. The
    /// RC-Astro keys are the tool names stored steps have always used.
    pub key: &'static str,
    pub category: Category,
    /// The provider's name, for a message before any machine has reported
    /// its own.
    pub name: &'static str,
    pub engine: Engine,
}

/// The key of Seiza's noise model as a provider.
pub const NOISE_MODEL: &str = "noise-model";
/// The noise model's name, as the processing controls show it.
pub const NOISE_MODEL_NAME: &str = "Seiza noise model";
/// The key of Seiza's sharpen model as a provider.
pub const SHARPEN_MODEL: &str = "sharpen-model";
/// The sharpen model's name, as the processing controls show it.
pub const SHARPEN_MODEL_NAME: &str = "Seiza sharpen model";
/// The key of Seiza's star removal model as a provider.
pub const STARLESS_MODEL: &str = "starless-model";
/// The star removal model's name, as the processing controls show it.
/// Whether a tool runs before the stretch only, on a picture's linear
/// inputs. The Seiza star removal model reads linear images and lists an
/// image's stars from its plate solution; on stretched layers it takes out
/// next to nothing.
pub fn before_stretch_only(provider: &str) -> bool {
    provider == STARLESS_MODEL
}

pub const STARLESS_MODEL_NAME: &str = "Seiza star removal model";

/// Every provider, in the order a chain runs their categories and a picker
/// lists them.
pub const PROVIDERS: [Provider; 7] = [
    Provider {
        key: super::graxpert::KEY,
        category: Category::Background,
        name: super::graxpert::NAME,
        engine: Engine::GraXpert,
    },
    Provider {
        key: "bxt",
        category: Category::Sharpen,
        name: "RC-Astro BlurXTerminator",
        engine: Engine::RcAstro,
    },
    Provider {
        key: SHARPEN_MODEL,
        category: Category::Sharpen,
        name: SHARPEN_MODEL_NAME,
        engine: Engine::SeizaSharpenModel,
    },
    Provider {
        key: "nxt",
        category: Category::Denoise,
        name: "RC-Astro NoiseXTerminator",
        engine: Engine::RcAstro,
    },
    Provider {
        key: NOISE_MODEL,
        category: Category::Denoise,
        name: NOISE_MODEL_NAME,
        engine: Engine::SeizaNoiseModel,
    },
    Provider {
        key: "sxt",
        category: Category::StarRemoval,
        name: "RC-Astro StarXTerminator",
        engine: Engine::RcAstro,
    },
    Provider {
        key: STARLESS_MODEL,
        category: Category::StarRemoval,
        name: STARLESS_MODEL_NAME,
        engine: Engine::SeizaStarlessModel,
    },
];

/// The provider with this key.
pub fn provider(key: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.key == key)
}

/// The category a provider key belongs to.
pub fn category_of(key: &str) -> Option<Category> {
    provider(key).map(|provider| provider.category)
}

/// Whether a provider is one of RC-Astro's tools.
pub fn is_rc_astro(key: &str) -> bool {
    provider(key).is_some_and(|found| found.engine == Engine::RcAstro)
}

thread_local! {
    /// Whether this thread is encoding a value for an identity.
    static FOR_IDENTITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a step being serialized on this thread is part of an identity.
pub fn encoding_identity() -> bool {
    FOR_IDENTITY.with(std::cell::Cell::get)
}

/// `value` as JSON for a cache or job identity. A step in it is encoded as
/// it was before providers, `{"tool", "parameters"}`, so every identity
/// made then is the one made now: a color job, a stretch, an emission
/// input. Use this, not `serde_json::to_vec`, wherever the bytes are hashed.
pub fn identity_json<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<u8>> {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            FOR_IDENTITY.with(|flag| flag.set(self.0));
        }
    }
    let _reset = Reset(FOR_IDENTITY.with(|flag| flag.replace(true)));
    serde_json::to_vec(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_list_one_category_after_another_in_run_order() {
        let categories: Vec<Category> = PROVIDERS.iter().map(|found| found.category).collect();
        let mut sorted = categories.clone();
        sorted.sort();
        assert_eq!(categories, sorted);
        assert_eq!(category_of("nxt"), Some(Category::Denoise));
        assert_eq!(category_of("noise-model"), Some(Category::Denoise));
        // The sharpen model is listed beside BlurXTerminator.
        assert_eq!(category_of("sharpen-model"), Some(Category::Sharpen));
        let sharpeners: Vec<&str> = PROVIDERS
            .iter()
            .filter(|found| found.category == Category::Sharpen)
            .map(|found| found.key)
            .collect();
        assert_eq!(sharpeners, ["bxt", "sharpen-model"]);
        assert!(!is_rc_astro("sharpen-model"));
        // The star removal model is listed beside StarXTerminator.
        let star_removers: Vec<&str> = PROVIDERS
            .iter()
            .filter(|found| found.category == Category::StarRemoval)
            .map(|found| found.key)
            .collect();
        assert_eq!(star_removers, ["sxt", "starless-model"]);
        assert!(!is_rc_astro("starless-model"));
        assert_eq!(category_of("gxt"), None);
        // GraXpert extracts the background, which a chain does first.
        assert_eq!(PROVIDERS[0].key, "graxpert");
        assert_eq!(category_of("graxpert"), Some(Category::Background));
        assert!(!is_rc_astro("graxpert"));
        assert_eq!(
            serde_json::to_string(&Category::Background).unwrap(),
            "\"background\""
        );
        // The stored spelling of a category.
        assert_eq!(
            serde_json::to_string(&Category::StarRemoval).unwrap(),
            "\"star_removal\""
        );
    }
}
