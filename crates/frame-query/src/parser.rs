use super::*;
use Kind::{Bool, Number, String as Text, Time};

struct Token {
    word: String,
    position: usize,
}

fn lex(input: &str) -> Result<Vec<Token>, Error> {
    let mut tokens = vec![];
    let mut chars = input.chars().enumerate().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        let position = i + 1;
        let fail = |message: &str| Error {
            input: "where",
            message: message.into(),
            position,
        };
        if tokens.len() >= 384 {
            return Err(fail("Expression has too many terms"));
        }
        let mut word = c.to_string();
        if c == '\'' || c == '"' {
            loop {
                let Some((_, ch)) = chars.next() else {
                    return Err(fail("Close the quoted string"));
                };
                if ch == c && chars.next_if(|x| x.1 == c).is_none() {
                    break;
                }
                word.push(ch);
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            while let Some((_, ch)) = chars.next_if(|x| x.1.is_ascii_alphanumeric() || x.1 == '_') {
                word.push(ch)
            }
            word.make_ascii_lowercase();
        } else if c.is_ascii_digit() || c == '.' {
            while let Some((_, ch)) = chars.next_if(|x| x.1.is_ascii_digit() || x.1 == '.') {
                word.push(ch)
            }
            if chars.next_if(|x| matches!(x.1, 'e' | 'E')).is_some() {
                word.push('e');
                if let Some((_, sign)) = chars.next_if(|x| matches!(x.1, '+' | '-')) {
                    word.push(sign)
                }
                while let Some((_, ch)) = chars.next_if(|x| x.1.is_ascii_digit()) {
                    word.push(ch)
                }
            }
        } else if let Some((_, ch)) = chars.next_if(|x| {
            matches!(
                (c, x.1),
                ('!' | '=' | '<' | '>', '=') | ('&', '&') | ('|', '|') | ('*', '*')
            )
        }) {
            word.push(ch);
        }
        tokens.push(Token { word, position });
    }
    tokens.push(Token {
        word: String::new(),
        position: input.chars().count() + 1,
    });
    Ok(tokens)
}

pub(super) fn parse(
    input: &str,
    schema: &[Field],
    fields: &mut BTreeSet<&'static str>,
) -> Result<Option<Expr>, Error> {
    if input.len() > 8192 {
        return Err(Error {
            input: "where",
            position: 1,
            message: "Expression exceeds 8192 bytes".into(),
        });
    }
    if input.trim().is_empty() {
        return Ok(None);
    }
    let mut p = Parser {
        tokens: lex(input)?,
        at: 0,
        schema,
        fields,
    };
    let expr = p.expression(0, 0)?;
    if !p.peek().is_empty() {
        return Err(p.error("Unexpected token"));
    }
    if expr.kind != Bool {
        return Err(p.at_error(0, "Expected a condition"));
    }
    Ok(Some(expr))
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    schema: &'a [Field],
    fields: &'a mut BTreeSet<&'static str>,
}

fn period(text: &str) -> Option<(i64, i64)> {
    let s = text.strip_suffix('z').unwrap_or(text).replace('t', " ");
    let (tail, length) = match s.len() {
        10 => (" 00:00:00", 86400),
        13 => (":00:00", 3600),
        16 => (":00", 60),
        19 => ("", 1),
        _ => return None,
    };
    let start = chrono::NaiveDateTime::parse_from_str(&(s + tail), "%Y-%m-%d %H:%M:%S")
        .ok()?
        .and_utc()
        .timestamp();
    Some((start, start + length - 1))
}

impl Parser<'_> {
    fn error(&self, msg: &str) -> Error {
        self.at_error(self.at, msg)
    }
    fn at_error(&self, index: usize, msg: &str) -> Error {
        Error {
            input: "where",
            message: msg.into(),
            position: self.tokens[index].position,
        }
    }
    fn peek(&self) -> &str {
        &self.tokens[self.at].word
    }
    fn take(&mut self, word: &str) -> bool {
        if self.peek() == word {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, word: &str) -> Result<(), Error> {
        if self.take(word) {
            Ok(())
        } else {
            Err(self.error(&format!("Expected {word}")))
        }
    }
    fn column(&mut self, name: &str, start: usize) -> Result<Expr, Error> {
        let (key, kind) = field(self.schema, name)
            .ok_or_else(|| self.at_error(start, &format!("Unknown field {name}")))?;
        self.fields.insert(key);
        Ok(Expr::new(Op::Field(key), kind, vec![]))
    }
    fn expression(&mut self, min: u8, depth: u8) -> Result<Expr, Error> {
        if depth > 32 {
            return Err(self.error("Expression is nested too deeply"));
        }
        let start = self.at;
        let word = self.peek().to_owned();
        if word.is_empty() {
            return Err(self.error("Expected a field or value"));
        }
        self.at += 1;
        let mut left = match word.as_str() {
            "(" => {
                let inner = self.expression(0, depth + 1)?;
                self.expect(")")?;
                inner
            }
            "not" | "!" | "-" => {
                let (prec, kind, op) = if word == "-" {
                    (6, Number, "neg")
                } else {
                    (3, Bool, "not")
                };
                let operand = self.expression(prec, depth + 1)?;
                if operand.kind != kind {
                    return Err(self.at_error(start, "Wrong operand type"));
                }
                Expr::function(op, kind, vec![operand])
            }
            "true" | "false" => Expr::new(Op::Literal(Value::Bool(word == "true")), Bool, vec![]),
            _ if word.starts_with(['\'', '"']) => {
                Expr::new(Op::Literal(Value::text(&word[1..]).folded()), Text, vec![])
            }
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                let n = word
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| self.at_error(start, "Invalid number"))?;
                Expr::new(Op::Literal(Value::Number(n)), Number, vec![])
            }
            _ if self.take("(") => {
                let mut args = Vec::new();
                if !self.take(")") {
                    loop {
                        args.push(self.expression(0, depth + 1)?);
                        if !self.take(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                self.function(&word, start, args)?
            }
            _ => self.column(&word, start)?,
        };
        loop {
            let prec = match self.peek() {
                "||" | "or" => 1,
                "&&" | "and" => 2,
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "between" | "like" | "in" | "not" => 3,
                "+" | "-" => 4,
                "*" | "/" | "%" => 5,
                "^" | "**" => 7,
                _ => break,
            };
            if prec < min {
                break;
            }
            if prec == 3 {
                left = self.comparison(left, depth + 1)?;
                continue;
            }
            let i = self.at;
            let op = self.peek().to_owned();
            self.at += 1;
            let right = self.expression(if prec == 7 { prec } else { prec + 1 }, depth + 1)?;
            let kind = if prec < 3 { Bool } else { Number };
            if left.kind != kind || right.kind != kind {
                return Err(self.at_error(i, "Wrong operand type"));
            }
            left = Expr::function(&op, kind, vec![left, right]);
        }
        Ok(left)
    }

    fn pair(&self, op: &str, a: &Expr, b: &Expr, index: usize) -> Result<Comparison, Error> {
        let period =
            if a.kind == Time
                && let Op::Literal(Value::Text(text)) = &b.op
            {
                Some(period(text).ok_or_else(|| {
                    self.at_error(index, "Expected a UTC date such as '2026-05-13'")
                })?)
            } else if a.kind != b.kind || (a.kind == Bool && !matches!(op, "==" | "!=")) {
                return Err(self.at_error(index, "Cannot compare these types"));
            } else {
                None
            };
        Ok(Comparison {
            op: op.into(),
            period,
        })
    }

    fn comparison(&mut self, left: Expr, depth: u8) -> Result<Expr, Error> {
        let start = self.at;
        let negate = self.take("not");
        let result = if self.take("between") {
            let low = self.expression(4, depth)?;
            self.expect("and")?;
            let high = self.expression(4, depth)?;
            self.function("between", start, vec![left, low, high])?
        } else if self.take("like") {
            let pat = self.expression(4, depth)?;
            self.function("like", start, vec![left, pat])?
        } else if self.take("in") {
            self.expect("(")?;
            let mut args = vec![left];
            let mut checks = vec![];
            loop {
                let i = self.at;
                let rhs = self.expression(4, depth)?;
                checks.push(self.pair("in", &args[0], &rhs, i)?);
                args.push(rhs);
                if !self.take(",") {
                    break;
                }
            }
            self.expect(")")?;
            Expr::new(Op::Compare(checks), Bool, args)
        } else {
            if negate {
                return Err(self.error("Expected between, in or like after not"));
            }
            let mut args = vec![left];
            let mut checks = vec![];
            while matches!(self.peek(), "==" | "!=" | "<" | ">" | "<=" | ">=") {
                let op = self.peek().to_owned();
                self.at += 1;
                let i = self.at;
                let rhs = self.expression(4, depth)?;
                checks.push(self.pair(&op, args.last().unwrap(), &rhs, i)?);
                args.push(rhs);
            }
            Expr::new(Op::Compare(checks), Bool, args)
        };
        Ok(if negate {
            Expr::function("not", Bool, vec![result])
        } else {
            result
        })
    }

    fn function(&mut self, name: &str, start: usize, mut args: Vec<Expr>) -> Result<Expr, Error> {
        let bad = || {
            self.at_error(
                start,
                &format!("Unknown function or invalid arguments for {name}"),
            )
        };
        let kinds: Vec<_> = args.iter().map(|a| a.kind).collect();
        let kind = match (name, kinds.as_slice()) {
            ("present" | "missing" | "isnan", [_]) => Bool,
            (
                "abs" | "sqrt" | "log" | "log10" | "mean" | "avg" | "min" | "max" | "median"
                | "mad" | "madstd" | "std" | "sigma" | "sum",
                [Number],
            ) => Number,
            ("count", [] | [_]) => Number,
            ("percentile", [Number, Number]) => {
                if !matches!(args[1].op,Op::Literal(Value::Number(q)) if (0.0..=100.0).contains(&q))
                {
                    return Err(self.at_error(start, "Percentile must be a number from 0 to 100"));
                }
                Number
            }
            ("between", [_, _, _]) => {
                let checks = vec![
                    self.pair("lo", &args[0], &args[1], start)?,
                    self.pair("hi", &args[0], &args[2], start)?,
                ];
                return Ok(Expr::new(Op::Compare(checks), Bool, args));
            }
            ("like", [Text, Text]) => {
                let Some(Expr {
                    op: Op::Literal(Value::Text(pat)),
                    ..
                }) = args.pop()
                else {
                    return Err(bad());
                };
                let pattern = regex::escape(&pat).replace('%', ".*").replace('_', ".");
                let re = regex::RegexBuilder::new(&format!(r"(?s)\A{pattern}\z"))
                    .size_limit(262144)
                    .build()
                    .map_err(|_| bad())?;
                return Ok(Expr::new(Op::Like(re), Bool, args));
            }
            ("includes", [Text, Text]) => Bool,
            ("has", [Bool]) if matches!(args[0].op, Op::Field(_)) => return Ok(args.remove(0)),
            ("has", [Text]) => {
                let Op::Literal(Value::Text(key)) = &args[0].op else {
                    return Err(bad());
                };
                let expr = self.column(key, start)?;
                if expr.kind != Bool {
                    return Err(self.at_error(start, "Expected a boolean flag"));
                }
                return Ok(expr);
            }
            ("angsep" | "contains", [Number, Number]) => {
                for key in ["ra", "dec"] {
                    args.push(self.column(key, start)?)
                }
                if name == "contains" {
                    for key in ["fov_w", "fov_h", "wcs_rotation", "mirrored"] {
                        args.push(self.column(key, start)?)
                    }
                    Bool
                } else {
                    Number
                }
            }
            _ => return Err(bad()),
        };
        Ok(Expr::function(name, kind, args))
    }
}
