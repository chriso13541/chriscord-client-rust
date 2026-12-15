//! JSON, keeping object order and unknown fields — files shared with the Go
//! client go back exactly as complete as they came.

use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

static NULL: Json = Json::Null;

impl Json {
    pub fn obj() -> Json { Json::Obj(vec![]) }
    /// Field `k` (Null if it isn't there). The last one wins, as in Go.
    pub fn get(&self, k: &str) -> &Json {
        match self {
            Json::Obj(v) => v.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or(&NULL),
            _ => &NULL,
        }
    }
    pub fn str(&self) -> &str { if let Json::Str(s) = self { s } else { "" } }
    pub fn opt_str(&self) -> Option<&str> { if let Json::Str(s) = self { Some(s) } else { None } }
    pub fn s(&self, k: &str) -> String { self.get(k).str().to_string() }
    /// Its own text, if it's text (or a number, in words).
    pub fn s_(&self) -> String { match self { Json::Str(s) => s.clone(), Json::Null => String::new(), x => x.to_string() } }
    pub fn i(&self, k: &str) -> i64 { self.get(k).int() }
    pub fn b(&self, k: &str) -> bool { matches!(self.get(k), Json::Bool(true)) }
    pub fn int(&self) -> i64 {
        match self { Json::Int(i) => *i, Json::Num(f) => *f as i64, _ => 0 }
    }
    pub fn arr(&self) -> &[Json] { if let Json::Arr(a) = self { a } else { &[] } }
    pub fn fields(&self) -> &[(String, Json)] { if let Json::Obj(o) = self { o } else { &[] } }
    pub fn is_null(&self) -> bool { matches!(self, Json::Null) }

    /// Field `k` to change, made (Null) if it isn't there.
    pub fn at(&mut self, k: &str) -> &mut Json {
        if !matches!(self, Json::Obj(_)) {
            *self = Json::obj();
        }
        let Json::Obj(v) = self else { unreachable!() };
        let i = match v.iter().rposition(|(n, _)| n == k) {
            Some(i) => i,
            None => { v.push((k.into(), Json::Null)); v.len() - 1 }
        };
        &mut v[i].1
    }
    pub fn set(&mut self, k: &str, v: impl Into<Json>) -> &mut Json { *self.at(k) = v.into(); self }
    pub fn remove(&mut self, k: &str) { if let Json::Obj(v) = self { v.retain(|(n, _)| n != k) } }

    pub fn parse(s: &str) -> Option<Json> {
        let mut p = P { b: s.as_bytes(), i: 0, depth: 0 };
        let v = p.value()?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }

    /// A top-level field exactly as it's written.
    pub fn raw<'a>(s: &'a str, k: &str) -> Option<&'a str> {
        let mut p = P { b: s.as_bytes(), i: 0, depth: 0 };
        if !p.eat(b'{') { return None; }
        loop {
            p.ws();
            let n = p.string()?;
            if !p.eat(b':') { return None; }
            p.ws();
            let at = p.i;
            p.value()?;
            if n == k { return s.get(at..p.i); }
            if !p.eat(b',') { return None; }
        }
    }
    /// As Go writes it: with `<`, `>` and `&` escaped (for hashes of it).
    pub fn go(&self) -> String { self.to_string().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029") }

    pub fn pretty(&self) -> String { let mut o = String::new(); self.write(&mut o, Some(0)); o }

    fn write(&self, o: &mut String, ind: Option<usize>) {
        let nl = |o: &mut String, n: usize| if ind.is_some() { o.push('\n'); (0..n).for_each(|_| o.push_str("  ")) };
        let d = ind.unwrap_or(0);
        match self {
            Json::Null => o.push_str("null"),
            Json::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            Json::Int(i) => { let _ = write!(o, "{i}"); }
            Json::Num(f) => { let _ = write!(o, "{f}"); }
            Json::Str(s) => quote(s, o),
            Json::Arr(a) if a.is_empty() => o.push_str("[]"),
            Json::Obj(a) if a.is_empty() => o.push_str("{}"),
            Json::Arr(a) => {
                o.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 { o.push(','); }
                    nl(o, d + 1);
                    v.write(o, ind.map(|x| x + 1));
                }
                nl(o, d);
                o.push(']');
            }
            Json::Obj(a) => {
                o.push('{');
                for (i, (k, v)) in a.iter().enumerate() {
                    if i > 0 { o.push(','); }
                    nl(o, d + 1);
                    quote(k, o);
                    o.push_str(if ind.is_some() { ": " } else { ":" });
                    v.write(o, ind.map(|x| x + 1));
                }
                nl(o, d);
                o.push('}');
            }
        }
    }
}

impl std::fmt::Display for Json {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut o = String::new();
        self.write(&mut o, None);
        f.write_str(&o)
    }
}

fn quote(s: &str, o: &mut String) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => { let _ = write!(o, "\\u{:04x}", c as u32); }
            c => o.push(c),
        }
    }
    o.push('"');
}

impl From<&str> for Json { fn from(s: &str) -> Json { Json::Str(s.into()) } }
impl From<String> for Json { fn from(s: String) -> Json { Json::Str(s) } }
impl From<&String> for Json { fn from(s: &String) -> Json { Json::Str(s.clone()) } }
impl From<bool> for Json { fn from(b: bool) -> Json { Json::Bool(b) } }
impl From<i64> for Json { fn from(i: i64) -> Json { Json::Int(i) } }
impl From<usize> for Json { fn from(i: usize) -> Json { Json::Int(i as i64) } }
impl From<Vec<Json>> for Json { fn from(a: Vec<Json>) -> Json { Json::Arr(a) } }

/// `jobj!{"a": 1i64, "b": "x"}`
#[macro_export]
macro_rules! jobj {
    ($($k:literal : $v:expr),* $(,)?) => { $crate::json::Json::Obj(vec![$(($k.to_string(), $crate::json::Json::from($v))),*]) };
}

struct P<'a> { b: &'a [u8], i: usize, depth: usize }

impl P<'_> {
    fn ws(&mut self) { while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') { self.i += 1 } }
    fn lit(&mut self, s: &str, v: Json) -> Option<Json> {
        self.b[self.i..].starts_with(s.as_bytes()).then(|| { self.i += s.len(); v })
    }
    fn eat(&mut self, c: u8) -> bool { self.ws(); if self.b.get(self.i) == Some(&c) { self.i += 1; true } else { false } }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        self.depth += 1;
        if self.depth > 200 { return None; } // a hostile server can't blow the stack
        let v = match *self.b.get(self.i)? {
            b'n' => self.lit("null", Json::Null),
            b't' => self.lit("true", Json::Bool(true)),
            b'f' => self.lit("false", Json::Bool(false)),
            b'"' => self.string().map(Json::Str),
            b'[' => {
                self.i += 1;
                let mut a = vec![];
                if !self.eat(b']') {
                    loop {
                        a.push(self.value()?);
                        if self.eat(b',') { continue }
                        if self.eat(b']') { break }
                        return None;
                    }
                }
                Some(Json::Arr(a))
            }
            b'{' => {
                self.i += 1;
                let mut a = vec![];
                if !self.eat(b'}') {
                    loop {
                        self.ws();
                        let k = self.string()?;
                        if !self.eat(b':') { return None }
                        a.push((k, self.value()?));
                        if self.eat(b',') { continue }
                        if self.eat(b'}') { break }
                        return None;
                    }
                }
                Some(Json::Obj(a))
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        };
        self.depth -= 1;
        v
    }
    fn number(&mut self) -> Option<Json> {
        let st = self.i;
        while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { self.i += 1 }
        let s = std::str::from_utf8(&self.b[st..self.i]).ok()?;
        let digits = s.trim_start_matches('-');
        if digits.len() > 1 && digits.starts_with('0') && digits.as_bytes()[1].is_ascii_digit() { return None }
        if let Ok(i) = s.parse::<i64>() { return Some(Json::Int(i)) }
        s.parse::<f64>().ok().filter(|f| f.is_finite()).map(Json::Num)
    }
    fn hex4(&mut self) -> Option<u32> {
        let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }
    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') { return None }
        self.i += 1;
        let mut o: Vec<u8> = vec![];
        loop {
            let st = self.i;
            while self.i < self.b.len() && !matches!(self.b[self.i], b'"' | b'\\' | 0..=0x1f) { self.i += 1 }
            o.extend_from_slice(&self.b[st..self.i]);
            match *self.b.get(self.i)? {
                b'"' => { self.i += 1; return String::from_utf8(o).ok() }
                b'\\' => {
                    let c = *self.b.get(self.i + 1)?;
                    self.i += 2;
                    let ch = match c {
                        b'n' => '\n', b'r' => '\r', b't' => '\t', b'b' => '\u{8}', b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => c as char,
                        b'u' => {
                            let a = self.hex4()?;
                            if (0xd800..0xdc00).contains(&a) && self.b[self.i..].starts_with(b"\\u") {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    char::from_u32(0x10000 + ((a - 0xd800) << 10) + (lo - 0xdc00))?
                                } else { self.i = save; '\u{fffd}' }
                            } else { char::from_u32(a).unwrap_or('\u{fffd}') }
                        }
                        _ => return None,
                    };
                    o.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let s = r#"{"a":[1,-2.5,null,true],"b":{"c":"x\"\\\n\u00e9\ud83e\udd80"},"a2":[],"z":{}}"#;
        let j = Json::parse(s).unwrap();
        assert_eq!(j.get("b").get("c").str(), "x\"\\\né🦀");
        assert_eq!(Json::parse(&j.to_string()).unwrap(), j);
        assert_eq!(Json::parse(&j.pretty()).unwrap(), j);
    }
    #[test]
    fn as_written() {
        assert_eq!(Json::raw(r#"{"a": {"x" : 1.50}, "b":[1 ,2]}"#, "a"), Some(r#"{"x" : 1.50}"#));
        assert_eq!(Json::raw(r#"{"a":1,"b":[1 ,2] }"#, "b"), Some("[1 ,2]"));
        assert_eq!(Json::from("<&>").go(), r#""\u003c\u0026\u003e""#);
    }
    #[test]
    fn refuses_junk() {
        for s in ["", "{", "[1,]", "{\"a\" 1}", "\"\n\"", "01", "nul", "{} x", "\"\\x\""] { assert!(Json::parse(s).is_none(), "{s}"); }
        assert!(Json::parse(&"[".repeat(100000)).is_none());
    }
}
