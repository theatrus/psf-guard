//! What a fused project is: the projects of several catalogs it joins, the
//! targets matched between them, and where each fused stack came from.

use psf_stacking::fuse::Cover;
use psf_stacking::ids::{DatabaseId, ImageId, ProjectId, TargetId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! fusion_id {
    ($name:ident, $what:literal) => {
        #[doc = concat!("The id of a ", $what, ", which never changes.")]
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            Serialize,
            Deserialize,
            ts_rs::TS,
        )]
        #[serde(transparent)]
        #[ts(type = "string")]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }

        impl rusqlite::ToSql for $name {
            fn to_sql(&self, assign: rusqlite::types::Assign) -> rusqlite::Result<()> {
                self.0.to_string().to_sql(assign)
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(
                value: rusqlite::types::ValueRef<'_>,
            ) -> rusqlite::types::FromSqlResult<Self> {
                value
                    .as_str()?
                    .parse()
                    .map_err(|error| rusqlite::types::FromSqlError::Other(Box::new(error)))
            }
        }
    };
}

fusion_id!(FusedProjectId, "fused project");
fusion_id!(FusedTargetId, "fused project's target");
fusion_id!(FusedStackId, "fused stack");

/// A project of one rig's catalog. Its GUID identifies it; the names are
/// what they were when it joined, so that it can still be described after
/// its catalog is removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "FusedProjectMember")]
pub struct Member {
    /// The catalog's id in the registry.
    pub catalog: DatabaseId,
    pub catalog_name: String,
    /// The project's GUID in that catalog.
    pub project: String,
    pub project_name: String,
}

/// A target of one member project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "FusedTargetMember")]
pub struct TargetMember {
    pub catalog: DatabaseId,
    /// The target's GUID in that catalog.
    pub target: String,
}

/// A project or a target of a catalog that a fused project does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct LeftOutSource {
    pub catalog: DatabaseId,
    /// The GUID of the project or target in that catalog.
    pub guid: String,
}

impl LeftOutSource {
    pub(crate) fn is_among(&self, others: &[Self]) -> bool {
        others.iter().any(|other| {
            other.catalog == self.catalog && other.guid.eq_ignore_ascii_case(&self.guid)
        })
    }
}

/// One patch of sky the members' targets share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct FusedTarget {
    pub id: FusedTargetId,
    /// Its row in the catalog of fused projects, whose stacks and pictures
    /// are kept as a rig's catalog keeps its own. Never used again.
    pub number: TargetId,
    pub name: String,
    /// The panel, in a mosaic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub panel: Option<u32>,
    pub members: Vec<TargetMember>,
}

/// Projects of several catalogs whose stacks are fused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct FusedProject {
    pub id: FusedProjectId,
    /// Its row in the catalog of fused projects. Never used again.
    pub number: ProjectId,
    pub name: String,
    /// How much of the sky its stacks cover.
    pub cover: Cover,
    /// Whether its targets are the panels of one mosaic, fused into one
    /// stack for each filter.
    pub mosaic: bool,
    pub members: Vec<Member>,
    pub targets: Vec<FusedTarget>,
    /// Goes up with every change, so that a page cannot save over a change
    /// it has not read.
    #[ts(type = "number")]
    pub revision: u64,
}

/// A fused project as a person describes it, before it is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct FusedProjectDraft {
    pub name: String,
    pub cover: Cover,
    #[serde(default)]
    pub mosaic: bool,
    pub members: Vec<Member>,
    pub targets: Vec<FusedTargetDraft>,
}

/// A target of a [`FusedProjectDraft`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct FusedTargetDraft {
    /// The target this changes. Absent for a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<FusedTargetId>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub panel: Option<u32>,
    pub members: Vec<TargetMember>,
}

/// A stack that a fused stack was made from, as it was then. It is written
/// once and never changed, and it has names as well as ids, so that it can
/// be read after a catalog is removed or a rig is renamed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackSource {
    /// The telescope and camera from the frames' headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub telescope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub focal_length_mm: Option<f64>,
    pub scale_arcsec: f64,

    pub catalog: DatabaseId,
    pub catalog_name: String,
    pub project: String,
    pub project_name: String,
    /// The target's GUID. Absent for a stack of a whole mosaic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<String>,
    pub target_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub panel: Option<u32>,

    /// The stack's build and its place in it, and the revision of its file.
    pub job: String,
    pub group: usize,
    /// Its telescope's place on a card that is itself fused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub telescope_index: Option<usize>,
    pub revision: String,
    /// The filter's name on that rig.
    pub filter: String,
    pub frames: Vec<SourceFrame>,
    pub exposure_seconds: f64,
    /// The nights its frames are from, as dates at the rig.
    pub nights: Vec<String>,
    /// The calibration masters its frames were calibrated with.
    pub masters: Vec<String>,

    /// How much of the fused stack is this stack's, 0 to 1.
    pub share: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub star_width_arcsec: Option<f64>,
    /// The part of the fused stack it does not cover, 0 to 1.
    pub missing: f64,
}

/// One frame of a [`StackSource`]: its GUID, and its row for a link while
/// the catalog is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct SourceFrame {
    pub image: ImageId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub guid: Option<String>,
}

/// A stack fused from the stacks of a project's members.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct FusedStack {
    pub id: FusedStackId,
    pub project: FusedProjectId,
    /// The target it shows. Absent for a mosaic, which shows them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<FusedTargetId>,
    pub filter: String,
    /// Identifies the stacks it was made from and how, so that a change to
    /// any of them can be seen.
    pub inputs: String,
    /// Identifies the canvas it is on, which the target's other filters
    /// share.
    pub canvas: String,
    #[ts(type = "number")]
    pub created_unix_seconds: i64,
    /// One sentence: what each stack counts for, and which pixels the fused
    /// stack is on.
    pub summary: String,
    /// Sentences a person should read about the result.
    pub notes: Vec<String>,
    pub sources: Vec<StackSource>,
}
