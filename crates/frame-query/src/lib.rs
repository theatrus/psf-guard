//! A typed, read-only expression over a collection of lights. The caller
//! supplies the schema, scope and data. Expressions never become SQL.
mod evaluate;
mod parser;

use serde::Serialize;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Number,
    String,
    Bool,
    Time,
}

#[derive(Debug, Serialize)]
pub struct Field {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub provider: &'static str,
    pub unit: &'static str,
    pub description: &'static str,
    pub aliases: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Missing,
    Number(f64),
    Text(Arc<str>),
    Bool(bool),
    Time(i64),
}
impl Value {
    pub fn number(n: f64) -> Self {
        if n.is_finite() {
            Self::Number(n)
        } else {
            Self::Missing
        }
    }
    pub fn text(s: &str) -> Self {
        Self::Text(s.into())
    }

    // Preserve original case for display and projection. Compare a folded
    // copy once per column value or literal.
    fn folded(self) -> Self {
        match self {
            Self::Text(s) => Self::Text(s.replace('\\', "/").to_lowercase().into()),
            v => v,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Error {
    pub input: &'static str,
    pub message: String,
    /// One-based character position.
    pub position: usize,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at column {}", self.message, self.position)
    }
}
impl std::error::Error for Error {}

#[derive(Debug)]
enum Op {
    Literal(Value),
    Field(&'static str),
    Compare(Vec<Comparison>),
    Like(regex::Regex),
    Function(String),
}
#[derive(Debug)]
struct Expr {
    op: Op,
    kind: Kind,
    args: Vec<Expr>,
}
impl Expr {
    fn new(op: Op, kind: Kind, args: Vec<Expr>) -> Self {
        Self { op, kind, args }
    }
    fn function(name: &str, kind: Kind, args: Vec<Expr>) -> Self {
        Self::new(Op::Function(name.into()), kind, args)
    }
}

pub trait ColumnSource {
    fn rows(&self) -> usize;
    fn value(&self, row: usize, field: &str) -> Value;
}

#[derive(Debug)]
pub struct Query {
    scope: Option<Expr>,
    predicate: Option<Expr>,
    order: Vec<(&'static str, bool)>,
    fields: BTreeSet<&'static str>,
}

pub fn field(schema: &[Field], name: &str) -> Option<(&'static str, Kind)> {
    schema
        .iter()
        .find(|f| {
            f.name.eq_ignore_ascii_case(name)
                || f.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
        .map(|f| (f.name, f.kind))
}

impl Query {
    /// Scope is applied before any aggregate in the predicate. Both use
    /// exactly the same grammar, field resolution and missing-value rules.
    pub fn parse(
        schema: &[Field],
        scope: &str,
        predicate: &str,
        sort: &str,
    ) -> Result<Self, Error> {
        let mut fields = BTreeSet::new();
        let scope = parser::parse(scope, schema, &mut fields).map_err(|e| Error {
            input: "scope",
            ..e
        })?;
        let predicate = parser::parse(predicate, schema, &mut fields)?;
        let mut order = Vec::new();
        if !sort.trim().is_empty() {
            let mut position = 1;
            for word in sort.split(',') {
                let term = word.trim();
                let (name, _) =
                    field(schema, term.strip_prefix('-').unwrap_or(term)).ok_or_else(|| Error {
                        input: "sort",
                        position,
                        message: format!("Unknown sort field {term}"),
                    })?;
                if order.len() >= 12 {
                    return Err(Error {
                        input: "sort",
                        position,
                        message: "Use at most 12 sort fields".into(),
                    });
                }
                fields.insert(name);
                order.push((name, term.starts_with('-')));
                position += word.chars().count() + 1;
            }
            if let Some((id, _)) = field(schema, "id") {
                order.push((id, false));
                fields.insert(id);
            }
        }
        Ok(Self {
            scope,
            predicate,
            order,
            fields,
        })
    }

    pub fn fields(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.fields.iter().copied()
    }
    pub fn is_empty(&self) -> bool {
        self.scope.is_none() && self.predicate.is_none() && self.order.is_empty()
    }
}

#[derive(Debug)]
struct Comparison {
    op: String,
    period: Option<(i64, i64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::*;
    use Value::{Bool as B, Missing, Number as N};
    struct Lights;
    impl ColumnSource for Lights {
        fn rows(&self) -> usize {
            5
        }
        fn value(&self, i: usize, field: &str) -> Value {
            match field {
                "id" => N((5 - i) as f64),
                "hfr" => [N(10.), N(2.), N(1.), N(2.), Missing][i].clone(),
                "flag" => [B(true), B(false), Missing, B(false), Missing][i].clone(),
                "path" => Value::text(r"C:\Sky\M31.fit"),
                "date" => Value::Time(86400 * i as i64 + 3600),
                "ra" => N(359.9),
                "dec" => N(0.),
                "fov_w" => N(1.),
                "fov_h" => N(0.1),
                "wcs_rotation" => N(90.),
                "mirrored" => B(false),
                _ => panic!(),
            }
        }
    }
    fn parse(scope: &str, q: &str, order: &str) -> Result<Query, Error> {
        let fields: Vec<_> = [
            ("id", Number),
            ("hfr", Number),
            ("date", Time),
            ("path", String),
            ("flag", Bool),
            ("ra", Number),
            ("dec", Number),
            ("fov_w", Number),
            ("fov_h", Number),
            ("wcs_rotation", Number),
            ("mirrored", Bool),
        ]
        .into_iter()
        .map(|(name, kind)| Field {
            name,
            kind,
            provider: "",
            unit: "",
            description: "",
            aliases: &[],
        })
        .collect();
        Query::parse(&fields, scope, q, order)
    }
    fn select(q: &str) -> Vec<usize> {
        parse("", q, "").unwrap().select(&Lights)
    }
    #[test]
    fn logic() {
        assert_eq!(select("not has('flag')"), [1, 3]);
        assert_eq!(select("!flag || missing(flag)"), [1, 2, 3, 4]);
        assert_eq!(select("not (flag and false) && true"), [0, 1, 2, 3, 4]);
        assert_eq!(select("hfr != 2"), [0, 2]);
        assert_eq!(
            select("present(hfr) && missing(hfr/0) && isnan(sqrt(-1))"),
            [0, 1, 2, 3]
        );
    }
    #[test]
    fn statistics() {
        assert_eq!(
            select("0 < HFR <= median(hfr) and hfr between mean(hfr)-3 and max(hfr)"),
            [1, 2, 3]
        );
        assert_eq!(
            select("id in (2, 4) and hfr < avg(hfr) && count(hfr)==4 && percentile(hfr, 25)==1.75"),
            [1, 3]
        );
        assert_eq!(
            parse("id <= 4", "hfr < mean(hfr)", "")
                .unwrap()
                .select(&Lights),
            [2]
        );
        assert_eq!(
            select("between(hfr, 2, 2) && mad(hfr)==0.5 && -2^2==-4 && 2**3**2==512"),
            [1, 3]
        );
        assert_eq!(
            parse("", "", "-hfr").unwrap().select(&Lights),
            [0, 3, 1, 2, 4]
        );
        assert!(parse("false", "hfr < percentile(hfr,5)", "")
            .unwrap()
            .select(&Lights)
            .is_empty());
    }
    #[test]
    fn strings_and_instants() {
        assert_eq!(
            select("date between '1970-01-02' and '1970-01-03T01:00Z' && path like 'c:/sky/M_1.%'"),
            [1, 2]
        );
        assert_eq!(
            select("date == '1970-01-05' and path not in ('a','b')"),
            [4]
        );
        assert_eq!(
            select("path == 'C:/sky/M31.FIT' and date > '1970-01-04'"),
            [4]
        );
        assert!(select("path like 'c:.*'").is_empty());
    }
    #[test]
    fn sky_rotation_and_wrap() {
        assert_eq!(
            select("angsep(0,0) < .2 && contains(359.9,.2) && !contains(0,0)"),
            [0, 1, 2, 3, 4]
        );
    }
    #[test]
    fn invalid() {
        assert_eq!(parse("", "hfr > bad", "").unwrap_err().position, 7);
        assert_eq!(parse("bad", "true", "").unwrap_err().input, "scope");
        assert_eq!(parse("", "", "bad").unwrap_err().input, "sort");
        for q in [
            "id +",
            "path < 4",
            "flag + 1",
            "hfr",
            "id == 'hello'",
            "date == 'bad'",
            "id > percentile(id,110)",
            "flag and (",
            "hfr like 'x'",
            "id in ()",
            "flag; delete",
            "has('id')",
            &"!".repeat(50),
        ] {
            assert!(parse("", q, "").is_err(), "{q}");
        }
    }
}
