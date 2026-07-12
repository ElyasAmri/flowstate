//! The guard/expression language: a line-for-line port of
//! `app/src/lib/flow/run/expr.ts` (the TS twin of the original harness guard
//! grammar). Total evaluation: an unknown path, a type mismatch, or a parse
//! gap yields a benign value (a guard that does not hold), never an error.
//!
//! Grammar: or := and ("||" and)* ; and := cmp ("&&" cmp)* ;
//!   cmp := unary (("=="|"!="|"<"|"<="|">"|">=") unary)? ;
//!   unary := "!" unary | atom ; atom := "(" or ")" | string | number | bool | path
//!
//! JS-coercion notes (the TS engine inherits JavaScript's `Number()`/`String()`
//! in comparisons; this port matches them for the value space flows actually
//! use — documented divergences: hex strings ("0x10") and "Infinity" do not
//! parse as numbers here, and string ordering is by Unicode scalar value
//! rather than UTF-16 code units; identical for ASCII and BMP text).

use crate::model::Value;
use std::collections::BTreeMap;

/// The state guards/sets see: flow variables plus the previous node's outcome.
pub struct EvalContext<'a> {
    pub vars: &'a BTreeMap<String, Value>,
    /// The outgoing node's outcome: `text`, `verdict`, `exit`, ... (None at start).
    pub outcome: Option<&'a BTreeMap<String, Value>>,
}

/// Resolve a dotted path. `outcome.*` reads the outcome; a bare name reads a var.
fn lookup(path: &str, ctx: &EvalContext) -> Option<Value> {
    match path.split_once('.') {
        None => ctx.vars.get(path).cloned(),
        Some(("outcome", tail)) => ctx.outcome.and_then(|o| o.get(tail).cloned()),
        Some(_) => None,
    }
}

/// Truthiness matching the harness: bool as-is, number != 0, non-empty string.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        // NB: JS `v !== 0` — NaN is truthy there, and `NaN != 0.0` is true here too.
        Value::Num(n) => *n != 0.0,
        Value::Str(s) => !s.is_empty(),
    }
}

/// JS `Number(value)` for the flow value space (see module divergence notes).
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Num(n) => *n,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Str(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
    }
}

/// JS `String(value)` for the flow value space.
pub fn to_js_string(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => {
            if n.is_nan() {
                "NaN".to_string()
            } else if n.is_infinite() {
                if *n > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
            } else if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
    }
}

// --- lexer -------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Tok {
    Num(f64),
    Str(String),
    Id(String),
    Op(&'static str),
}

const TWO_CHAR_OPS: [&str; 6] = ["||", "&&", "==", "!=", "<=", ">="];

fn lex(src: &str) -> Vec<Tok> {
    let cs: Vec<char> = src.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            let mut j = i + 1;
            while j < cs.len() && cs[j] != c {
                j += 1;
            }
            toks.push(Tok::Str(cs[i + 1..j].iter().collect()));
            i = j + 1;
            continue;
        }
        if i + 1 < cs.len() {
            let pair: String = cs[i..i + 2].iter().collect();
            if let Some(op) = TWO_CHAR_OPS.iter().find(|o| **o == pair) {
                toks.push(Tok::Op(op));
                i += 2;
                continue;
            }
        }
        if let Some(op) = match c {
            '(' => Some("("),
            ')' => Some(")"),
            '!' => Some("!"),
            '<' => Some("<"),
            '>' => Some(">"),
            _ => None,
        } {
            toks.push(Tok::Op(op));
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;
            while j < cs.len() && cs[j].is_ascii_digit() {
                j += 1;
            }
            let s: String = cs[i..j].iter().collect();
            toks.push(Tok::Num(s.parse().unwrap_or(f64::NAN)));
            i = j;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let mut j = i;
            while j < cs.len() && (cs[j].is_ascii_alphanumeric() || cs[j] == '_' || cs[j] == '.') {
                j += 1;
            }
            toks.push(Tok::Id(cs[i..j].iter().collect()));
            i = j;
            continue;
        }
        // Unknown character: skip it (keep evaluation total).
        i += 1;
    }
    toks
}

// --- recursive-descent parser + evaluator --------------------------------------

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    ctx: &'a EvalContext<'a>,
}

impl<'a> Parser<'a> {
    /// Evaluate the whole expression; a benign `false` on any parse gap.
    fn eval(&mut self) -> Value {
        if self.toks.is_empty() {
            return Value::Bool(false);
        }
        self.or()
    }

    fn is_op(&self, v: &str) -> bool {
        matches!(self.toks.get(self.pos), Some(Tok::Op(op)) if *op == v)
    }

    fn or(&mut self) -> Value {
        let mut left = self.and();
        while self.is_op("||") {
            self.pos += 1;
            let right = self.and();
            left = Value::Bool(truthy(&left) || truthy(&right));
        }
        left
    }

    fn and(&mut self) -> Value {
        let mut left = self.cmp();
        while self.is_op("&&") {
            self.pos += 1;
            let right = self.cmp();
            left = Value::Bool(truthy(&left) && truthy(&right));
        }
        left
    }

    fn cmp(&mut self) -> Value {
        let left = self.unary();
        if let Some(Tok::Op(op)) = self.toks.get(self.pos) {
            if ["==", "!=", "<", "<=", ">", ">="].contains(op) {
                let op = *op;
                self.pos += 1;
                let right = self.unary();
                return Value::Bool(compare(op, &left, &right));
            }
        }
        left
    }

    fn unary(&mut self) -> Value {
        if self.is_op("!") {
            self.pos += 1;
            let v = self.unary();
            return Value::Bool(!truthy(&v));
        }
        self.atom()
    }

    fn atom(&mut self) -> Value {
        let Some(t) = self.toks.get(self.pos).cloned() else {
            return Value::Bool(false);
        };
        if let Tok::Op("(") = t {
            self.pos += 1;
            let v = self.or();
            if self.is_op(")") {
                self.pos += 1;
            }
            return v;
        }
        self.pos += 1;
        match t {
            Tok::Num(n) => Value::Num(n),
            Tok::Str(s) => Value::Str(s),
            Tok::Id(id) => match id.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => lookup(&id, self.ctx).unwrap_or(Value::Bool(false)),
            },
            Tok::Op(_) => Value::Bool(false),
        }
    }
}

/// Compare two values. Numbers compare numerically; otherwise by string form.
fn compare(op: &str, a: &Value, b: &Value) -> bool {
    match op {
        "==" => return eq(a, b),
        "!=" => return !eq(a, b),
        _ => {}
    }
    let na = to_number(a);
    let nb = to_number(b);
    if !na.is_nan() && !nb.is_nan() {
        match op {
            "<" => na < nb,
            "<=" => na <= nb,
            ">" => na > nb,
            ">=" => na >= nb,
            _ => false,
        }
    } else {
        let x = to_js_string(a);
        let y = to_js_string(b);
        match op {
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            ">=" => x >= y,
            _ => false,
        }
    }
}

/// Equality: same type compares directly; cross-type compares by string form.
fn eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x == y,
        // NB: JS `===` — NaN == NaN is false, matching f64 PartialEq.
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        _ => to_js_string(a) == to_js_string(b),
    }
}

/// Evaluate `src` to a Value against `ctx`. Total: never errors.
pub fn eval_expr(src: &str, ctx: &EvalContext) -> Value {
    Parser {
        toks: lex(src),
        pos: 0,
        ctx,
    }
    .eval()
}

/// Evaluate `src` as a boolean guard (truthiness of the result).
pub fn eval_guard(src: &str, ctx: &EvalContext) -> bool {
    truthy(&eval_expr(src, ctx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    fn s(v: &str) -> Value {
        Value::Str(v.to_string())
    }
    fn n(v: f64) -> Value {
        Value::Num(v)
    }

    #[test]
    fn reads_vars_and_outcome_paths() {
        let v = vars(&[("addr_verdict", s("sufficient"))]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        assert_eq!(eval_expr("addr_verdict", &ctx), s("sufficient"));
        assert_eq!(eval_expr("ghost", &ctx), Value::Bool(false));
        assert_eq!(eval_expr("outcome.text", &ctx), Value::Bool(false));

        let empty = vars(&[]);
        let out = vars(&[("text", s("hi")), ("exit", n(0.0))]);
        let ctx = EvalContext {
            vars: &empty,
            outcome: Some(&out),
        };
        assert_eq!(eval_expr("outcome.text", &ctx), s("hi"));
        assert_eq!(eval_expr("outcome.exit", &ctx), n(0.0));
    }

    #[test]
    fn string_and_numeric_comparisons() {
        let v = vars(&[("addr_verdict", s("sufficient")), ("n", n(5.0))]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        assert!(eval_guard("addr_verdict == \"sufficient\"", &ctx));
        assert!(!eval_guard("addr_verdict == \"ambiguous\"", &ctx));
        assert!(eval_guard("n >= 3", &ctx));
        assert!(!eval_guard("n >= 10", &ctx));

        let empty = vars(&[]);
        let out = vars(&[("exit", n(1.0))]);
        let ctx = EvalContext {
            vars: &empty,
            outcome: Some(&out),
        };
        assert!(!eval_guard("outcome.exit == 0", &ctx));
    }

    #[test]
    fn boolean_logic_negation_grouping() {
        let v = vars(&[("a", n(1.0)), ("b", s("x"))]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        assert!(eval_guard("a == 1 && b == \"x\"", &ctx));
        assert!(eval_guard("a == 1 || a == 2", &ctx));
        assert!(!eval_guard("!(a == 1)", &ctx));
    }

    #[test]
    fn string_literals_verbatim() {
        let v = vars(&[]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        assert_eq!(eval_expr("\"issued\"", &ctx), s("issued"));
        assert_eq!(eval_expr("'rejected'", &ctx), s("rejected"));
    }

    #[test]
    fn truthiness_matches_harness() {
        let v = vars(&[
            ("flag", Value::Bool(true)),
            ("empty", s("")),
            ("name", s("x")),
            ("count", n(0.0)),
        ]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        assert!(eval_guard("flag", &ctx));
        assert!(!eval_guard("empty", &ctx));
        assert!(eval_guard("name", &ctx));
        assert!(!eval_guard("count", &ctx));
    }

    #[test]
    fn js_cross_type_coercions() {
        let v = vars(&[]);
        let ctx = EvalContext {
            vars: &v,
            outcome: None,
        };
        // eq across types compares string forms: '0' == 0.
        assert!(eval_guard("'0' == 0", &ctx));
        assert!(eval_guard("'true' == true", &ctx));
        // Ordering coerces to numbers when both sides parse: '10' > 9.
        assert!(eval_guard("'10' > 9", &ctx));
        // Non-numeric falls back to string ordering: "b" > "a".
        assert!(eval_guard("'b' > 'a'", &ctx));
        // Empty string counts as 0 in numeric context.
        assert!(eval_guard("'' == 0", &ctx) == false); // eq is by string form: "" != "0"
        assert!(eval_guard("'' < 1", &ctx)); // ordering is numeric: 0 < 1
    }
}
