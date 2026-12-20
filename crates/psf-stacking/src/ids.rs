//! Target Scheduler row ids, each its own type so a project id cannot be
//! passed where a target id belongs. Each serializes, and binds in SQL, as
//! the plain integer.

macro_rules! row_id {
    ($name:ident, $what:literal) => {
        #[doc = concat!("The id of a Target Scheduler ", $what, " row.")]
        #[derive(
            Debug,
            Default,
            Clone,
            Copy,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            serde::Serialize,
            serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub i32);

        impl $name {
            /// The plain integer.
            pub fn get(self) -> i32 {
                self.0
            }

            /// The id's bytes, for fingerprints that hash it.
            pub fn to_le_bytes(self) -> [u8; 4] {
                self.0.to_le_bytes()
            }
        }

        impl From<i32> for $name {
            fn from(id: i32) -> Self {
                Self(id)
            }
        }

        impl From<$name> for i64 {
            fn from(id: $name) -> Self {
                i64::from(id.0)
            }
        }

        impl TryFrom<i64> for $name {
            type Error = std::num::TryFromIntError;
            fn try_from(value: i64) -> Result<Self, Self::Error> {
                i32::try_from(value).map(Self)
            }
        }

        impl std::str::FromStr for $name {
            type Err = std::num::ParseIntError;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        /// Written as a plain `number` in the browser's types, as on the wire.
        #[cfg(feature = "ts")]
        impl ts_rs::TS for $name {
            type WithoutGenerics = Self;
            type OptionInnerType = Self;
            fn name(_: &ts_rs::Config) -> String {
                String::from("number")
            }
            fn inline(cfg: &ts_rs::Config) -> String {
                <Self as ts_rs::TS>::name(cfg)
            }
        }

        /// Described as a plain integer, as on the wire.
        #[cfg(feature = "schema")]
        impl schemars::JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }
            fn schema_name() -> std::borrow::Cow<'static, str> {
                <i32 as schemars::JsonSchema>::schema_name()
            }
            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                <i32 as schemars::JsonSchema>::json_schema(generator)
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(
                value: rusqlite::types::ValueRef<'_>,
            ) -> rusqlite::types::FromSqlResult<Self> {
                i32::column_result(value).map(Self)
            }
        }

        impl rusqlite::ToSql for $name {
            fn to_sql(&self, assign: rusqlite::types::Assign) -> rusqlite::Result<()> {
                self.0.to_sql(assign)
            }
        }
    };
}

row_id!(ProjectId, "project");
row_id!(TargetId, "target");
row_id!(ImageId, "acquired image");

/// The target a stack group belongs to: one target, or a whole mosaic
/// project. Stack indices store it as the target's id, or as the project's
/// id negated for a mosaic, so it never equals a real target's id.
#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct StackTarget(pub i32);

impl StackTarget {
    /// The group of one target, or of the whole project when `mosaic`.
    pub fn new(project: ProjectId, target: TargetId, mosaic: bool) -> Self {
        if mosaic {
            Self::mosaic(project)
        } else {
            Self::from(target)
        }
    }

    /// The group of a whole mosaic project.
    pub fn mosaic(project: ProjectId) -> Self {
        Self(-project.0)
    }

    /// Whether the group is a whole mosaic project.
    pub fn is_mosaic(self) -> bool {
        self.0 < 0
    }

    /// The target, unless the group is a mosaic.
    pub fn target(self) -> Option<TargetId> {
        (self.0 > 0).then_some(TargetId(self.0))
    }

    /// The stored integer.
    pub fn get(self) -> i32 {
        self.0
    }

    /// The stored integer's bytes, for fingerprints that hash it.
    pub fn to_le_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

impl From<TargetId> for StackTarget {
    fn from(target: TargetId) -> Self {
        Self(target.0)
    }
}

impl std::fmt::Display for StackTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Written as a plain `number` in the browser's types, as on the wire.
#[cfg(feature = "ts")]
impl ts_rs::TS for StackTarget {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(_: &ts_rs::Config) -> String {
        String::from("number")
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        <Self as ts_rs::TS>::name(cfg)
    }
}

/// The id of a catalog in the database registry: the slug its URLs use.
/// It serializes as the plain string.
#[derive(
    Debug,
    Default,
    Clone,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct DatabaseId(String);

impl DatabaseId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl std::fmt::Display for DatabaseId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for DatabaseId {
    type Err = std::convert::Infallible;
    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Ok(Self::new(id))
    }
}

impl From<String> for DatabaseId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for DatabaseId {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}

impl From<DatabaseId> for String {
    fn from(id: DatabaseId) -> Self {
        id.0
    }
}

impl AsRef<str> for DatabaseId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// A catalog's derived files live in a folder named by its id.
impl AsRef<std::path::Path> for DatabaseId {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

/// Lets a map keyed by `DatabaseId` be looked up with a `&str`.
impl std::borrow::Borrow<str> for DatabaseId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for DatabaseId {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for DatabaseId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<String> for DatabaseId {
    fn eq(&self, other: &String) -> bool {
        &self.0 == other
    }
}

impl PartialEq<DatabaseId> for str {
    fn eq(&self, other: &DatabaseId) -> bool {
        self == other.0
    }
}

impl PartialEq<DatabaseId> for &str {
    fn eq(&self, other: &DatabaseId) -> bool {
        *self == other.0
    }
}

impl PartialEq<DatabaseId> for String {
    fn eq(&self, other: &DatabaseId) -> bool {
        *self == other.0
    }
}

#[cfg(feature = "ts")]
impl ts_rs::TS for DatabaseId {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(_: &ts_rs::Config) -> String {
        String::from("string")
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        <Self as ts_rs::TS>::name(cfg)
    }
}

/// Described as a plain string, as on the wire.
#[cfg(feature = "schema")]
impl schemars::JsonSchema for DatabaseId {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        <String as schemars::JsonSchema>::schema_name()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <String as schemars::JsonSchema>::json_schema(generator)
    }
}

impl rusqlite::ToSql for DatabaseId {
    fn to_sql(&self, assign: rusqlite::types::Assign) -> rusqlite::Result<()> {
        self.0.as_str().to_sql(assign)
    }
}

impl rusqlite::types::FromSql for DatabaseId {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        String::column_result(value).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_serializes_and_binds_as_its_integer() {
        assert_eq!(serde_json::to_string(&TargetId(42)).unwrap(), "42");
        assert_eq!(
            serde_json::from_str::<ProjectId>("7").unwrap(),
            ProjectId(7)
        );
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let bound: i32 = conn
            .query_row("SELECT ?1", [ImageId(9)], |row| row.get(0))
            .unwrap();
        assert_eq!(bound, 9);
    }

    #[test]
    fn a_mosaic_group_never_matches_a_target() {
        let mosaic = StackTarget::mosaic(ProjectId(7));
        assert!(mosaic.is_mosaic());
        assert_eq!(mosaic.target(), None);
        assert_ne!(mosaic, StackTarget::from(TargetId(7)));
        assert_eq!(serde_json::to_string(&mosaic).unwrap(), "-7");
        let target = StackTarget::new(ProjectId(7), TargetId(3), false);
        assert_eq!(target.target(), Some(TargetId(3)));
    }
}
