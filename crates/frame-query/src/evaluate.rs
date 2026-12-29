use super::*;
use std::{cmp::Ordering, collections::HashMap};
use Value::{Bool, Missing, Number, Text, Time};

fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Number(x), Number(y)) => x.partial_cmp(y),
        (Text(x), Text(y)) => Some(x.cmp(y)),
        (Bool(x), Bool(y)) => Some(x.cmp(y)),
        (Time(x), Time(y)) => Some(x.cmp(y)),
        _ => None,
    }
}
impl Comparison {
    fn test(&self, a: &Value, b: &Value) -> Value {
        let ord = if let (Some((lo, hi)), Time(t)) = (self.period, a) {
            t.cmp(t.clamp(&lo, &hi))
        } else if let Some(ord) = compare(a, b) {
            ord
        } else {
            return Missing;
        };
        Bool(match self.op.as_str() {
            "==" | "in" => ord.is_eq(),
            "!=" => !ord.is_eq(),
            "<" => ord.is_lt(),
            ">" => ord.is_gt(),
            ">=" | "lo" => !ord.is_lt(),
            "<=" | "hi" => !ord.is_gt(),
            _ => unreachable!(),
        })
    }
}

fn percentile(xs: &[f64], q: f64) -> f64 {
    let at = (xs.len() - 1) as f64 * (q / 100.0);
    let i = at.floor() as usize;
    xs[i] + (xs[at.ceil() as usize] - xs[i]) * at.fract()
}

fn aggregate(name: &str, input: &[Value], quantile: f64) -> Value {
    if name == "count" {
        return Number(input.iter().filter(|v| !matches!(v, Missing)).count() as f64);
    }
    let mut xs: Vec<f64> = input
        .iter()
        .filter_map(|x| match x {
            Number(n) => Some(*n),
            _ => None,
        })
        .collect();
    if xs.is_empty() {
        return Missing;
    }
    let n = xs.len() as f64;
    Value::number(match name {
        "sum" => xs.iter().sum(),
        "avg" | "mean" => xs.iter().sum::<f64>() / n,
        "std" | "sigma" => {
            let mean = xs.iter().sum::<f64>() / n;
            (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt()
        }
        "min" => xs.into_iter().fold(f64::INFINITY, f64::min),
        "max" => xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
        _ => {
            xs.sort_unstable_by(f64::total_cmp);
            if name == "percentile" {
                return Value::number(percentile(&xs, quantile));
            }
            let median = percentile(&xs, 50.);
            if name == "median" {
                return Value::number(median);
            }
            for x in &mut xs {
                *x = (*x - median).abs()
            }
            xs.sort_unstable_by(f64::total_cmp);
            percentile(&xs, 50.) * if name == "madstd" { 1.4826 } else { 1. }
        }
    })
}

fn sky(args: &[&Value]) -> Value {
    let [Number(ra), Number(dec), Number(center), Number(lat), rest @ ..] = args else {
        return Missing;
    };
    if dec.abs() > 90. || lat.abs() > 90. {
        return Missing;
    }
    let (s, c) = (ra - center).to_radians().sin_cos();
    let (sd, cd) = dec.to_radians().sin_cos();
    let (sl, cl) = lat.to_radians().sin_cos();
    let east = cd * s;
    let north = cl * sd - sl * cd * c;
    let z = sl * sd + cl * cd * c;
    if rest.is_empty() {
        return Value::number(east.hypot(north).atan2(z).to_degrees());
    }
    let [Number(w), Number(h), Number(angle), Bool(mirrored)] = rest else {
        return Missing;
    };
    if z <= 0. {
        return Bool(false);
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let right = if *mirrored { east } else { -east };
    let x = (right * cos + north * sin) / z;
    let y = (north * cos - right * sin) / z;
    Bool(x.abs() <= w.to_radians() / 2. && y.abs() <= h.to_radians() / 2.)
}

fn scalar(op: &Op, a: &[&Value]) -> Value {
    match op {
        Op::Compare(checks) => {
            let any = checks[0].op == "in";
            let mut result = Bool(!any);
            for (i, check) in checks.iter().enumerate() {
                let lhs = if any || check.op == "hi" { 0 } else { i };
                match check.test(a[lhs], a[i + 1]) {
                    Bool(b) if b == any => return Bool(b),
                    Missing => result = Missing,
                    _ => {}
                }
            }
            result
        }
        Op::Like(re) => match a[0] {
            Text(s) => Bool(re.is_match(s)),
            _ => Missing,
        },
        Op::Function(name) => match (name.as_str(), a) {
            ("present", [x]) => Bool(!matches!(x, Missing)),
            ("missing" | "isnan", [x]) => Bool(matches!(x, Missing)),
            ("not", [Bool(x)]) => Bool(!x),
            ("and" | "&&", [Bool(false), _] | [_, Bool(false)]) => Bool(false),
            ("and" | "&&", [Bool(true), Bool(true)]) => Bool(true),
            ("or" | "||", [Bool(true), _] | [_, Bool(true)]) => Bool(true),
            ("or" | "||", [Bool(false), Bool(false)]) => Bool(false),
            ("includes", [Text(x), Text(y)]) => Bool(x.contains(y.as_ref())),
            ("contains" | "angsep", _) => sky(a),
            (name, [Number(x)]) => Value::number(match name {
                "abs" => x.abs(),
                "neg" => -x,
                "sqrt" => x.sqrt(),
                "log" => x.ln(),
                "log10" => x.log10(),
                _ => return Missing,
            }),
            (name, [Number(x), Number(y)]) => Value::number(match name {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => x / y,
                "%" => x % y,
                "^" | "**" => x.powf(*y),
                _ => return Missing,
            }),
            _ => Missing,
        },
        _ => unreachable!(),
    }
}

// A literal or aggregate is a single value even in a large catalog.
enum Column<'a> {
    Constant(Value),
    Borrowed(&'a [Value]),
    Computed(Vec<Value>),
}
impl Column<'_> {
    fn at(&self, i: usize) -> &Value {
        match self {
            Self::Constant(v) => v,
            Self::Borrowed(v) => &v[i],
            Self::Computed(v) => &v[i],
        }
    }
}
type Columns = HashMap<&'static str, Vec<Value>>;
impl Expr {
    fn eval<'a>(&self, columns: &'a Columns, n: usize) -> Column<'a> {
        match &self.op {
            Op::Literal(v) => return Column::Constant(v.clone()),
            Op::Field(k) => return Column::Borrowed(&columns[k]),
            _ => {}
        }
        let args: Vec<_> = self.args.iter().map(|e| e.eval(columns, n)).collect();
        if let Op::Function(name) = &self.op
            && matches!(
                name.as_str(),
                "min"
                    | "max"
                    | "avg"
                    | "mean"
                    | "median"
                    | "mad"
                    | "madstd"
                    | "sigma"
                    | "std"
                    | "count"
                    | "sum"
                    | "percentile"
            )
        {
            if args.is_empty() {
                return Column::Constant(Number(n as f64));
            }
            let q = match args.get(1).map(|v| v.at(0)) {
                Some(Number(q)) => *q,
                _ => 50.,
            };
            let broadcast;
            let input = match &args[0] {
                Column::Borrowed(v) => *v,
                Column::Computed(v) => v.as_slice(),
                Column::Constant(v) => {
                    broadcast = vec![v.clone(); n];
                    &broadcast
                }
            };
            return Column::Constant(aggregate(name, input, q));
        }
        let mut values = Vec::with_capacity(args.len());
        Column::Computed(
            (0..n)
                .map(|i| {
                    values.clear();
                    values.extend(args.iter().map(|v| v.at(i)));
                    scalar(&self.op, &values)
                })
                .collect(),
        )
    }
}

impl Query {
    pub fn select(&self, source: &impl ColumnSource) -> Vec<usize> {
        let mut rows: Vec<_> = (0..source.rows()).collect();
        let mut columns: Columns = self
            .fields()
            .map(|key| {
                (
                    key,
                    rows.iter()
                        .map(|&i| source.value(i, key).folded())
                        .collect(),
                )
            })
            .collect();
        if let Some(scope) = &self.scope {
            let mask = scope.eval(&columns, rows.len());
            rows.retain(|&i| *mask.at(i) == Bool(true));
            drop(mask);
            for values in columns.values_mut() {
                for (out, &i) in rows.iter().enumerate() {
                    values.swap(out, i)
                }
                values.truncate(rows.len());
            }
        }
        let mut indices: Vec<_> = (0..rows.len()).collect();
        if let Some(expr) = &self.predicate {
            let mask = expr.eval(&columns, rows.len());
            indices.retain(|&i| *mask.at(i) == Bool(true));
        }
        if !self.order.is_empty() {
            indices.sort_by(|&i, &j| {
                for (key, desc) in &self.order {
                    let col = &columns[key];
                    let ord = match (&col[i], &col[j]) {
                        (Missing, Missing) => continue,
                        (Missing, _) => Ordering::Greater,
                        (_, Missing) => Ordering::Less,
                        (a, b) => {
                            let ord = compare(a, b).unwrap_or(Ordering::Equal);
                            if *desc {
                                ord.reverse()
                            } else {
                                ord
                            }
                        }
                    };
                    if !ord.is_eq() {
                        return ord;
                    }
                }
                Ordering::Equal
            });
        }
        indices.into_iter().map(|i| rows[i]).collect()
    }
}
