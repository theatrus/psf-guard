//! Target Scheduler row ids, each its own type so a project id cannot be
//! passed where a target id belongs. Each serializes, and binds in SQL, as
//! the plain integer.

macro_rules! row_id {
    ($name:ident, $what:literal) => {
        #[doc = concat!("The id of a Target Scheduler ", $what, " row.")]
        #[derive(
            Debug,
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
}
