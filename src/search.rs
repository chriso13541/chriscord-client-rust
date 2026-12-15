//! Finding messages (search.go). The server can't read them, so this app
//! does the matching: it asks for the history a page at a time, newest
//! first, already narrowed to what the server can see (who, where, when,
//! whether there are files), opens each message and looks.
//!
//! What's typed is Discord-style: from:, has:, in:, date:, before: and
//! after:, and everything else is words to find ("quotes" for a phrase).

use crate::session::{Msg, State};
use crate::util;
use std::ops::Range;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

pub const HAS: [(&str, &str, &str); 5] = [("link", "link", "Links"), ("image", "image", "Images"), ("video", "movie", "Videos"), ("audio", "music_note", "Audio"), ("file", "attach_file", "Files")];
const KEYS: [&str; 6] = ["from", "has", "in", "date", "before", "after"];

/// Lowercase words, without accents.
fn tokens(s: &str) -> Vec<String> {
    let (mut out, mut w) = (vec![], String::new());
    for c in s.nfd() {
        if is_combining_mark(c) { continue; }
        if c.is_alphanumeric() { w.extend(c.to_lowercase()); } else if !w.is_empty() { out.push(std::mem::take(&mut w)); }
    }
    if !w.is_empty() { out.push(w); }
    out
}

/// A search, taken apart.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Query { pub text: String, pub from: String, pub has: Vec<String>, pub channel: String, pub after: Option<i64>, pub before: Option<i64> }

/// A filter in what's typed: where its name and value are.
pub struct Filter { pub key: &'static str, pub name: Range<usize>, pub value: Range<usize> }
pub fn filters(t: &str) -> Vec<Filter> {
    let mut out = vec![];
    let mut i = 0;
    while i < t.len() {
        let rest = &t[i..];
        let c = rest.chars().next().unwrap();
        if c.is_whitespace() { i += c.len_utf8(); continue; }
        let found = KEYS.iter().find(|k| rest.get(..k.len()).is_some_and(|r| r.eq_ignore_ascii_case(k)) && rest[k.len()..].starts_with(':'));
        let Some(k) = found else { i += rest.find(char::is_whitespace).unwrap_or(rest.len()); continue };
        let v = &rest[k.len() + 1..];
        let n = if let Some(q) = v.strip_prefix('"') { q.find('"').map_or(v.len(), |e| e + 2) } else { v.find(char::is_whitespace).unwrap_or(v.len()) };
        let at = i + k.len() + 1;
        out.push(Filter { key: k, name: i..at, value: at..at + n });
        i = at + n;
    }
    out
}
pub fn unquote(v: &str) -> &str { let v = v.strip_prefix('"').unwrap_or(v); v.strip_suffix('"').unwrap_or(v) }

/// A day, two with ".." between, or today, yesterday, week or month: from
/// when, until when.
pub fn dates(v: &str) -> Option<(i64, i64)> {
    let l = util::local(util::now());
    let (y, m, d) = (l.y as i64, l.mon as i64 + 1, l.d as i64);
    let today = |a: i64| util::midnight(y, m, d, a);
    let day = |s: &str, add: i64| { let p: Vec<&str> = s.split('-').collect(); let [a, b, c] = p[..] else { return None }; if a.len() != 4 || b.len() != 2 || c.len() != 2 { return None; } let (y, m, d) = (a.parse().ok()?, b.parse().ok()?, c.parse().ok()?); if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; } let t = util::midnight(y, m, d, 0); (util::local(t + 43200).d as i64 == d).then(|| util::midnight(y, m, d, add)) };
    Some(match v.to_lowercase().as_str() {
        "today" => (today(0), today(1)), "yesterday" => (today(-1), today(0)), "week" => (today(-6), today(1)), "month" => (today(-29), today(1)),
        v => { let (a, b) = v.split_once("..").unwrap_or((v, v)); let (x, z) = (day(a, 0)?, day(b, 0)?); if x <= z { (x, day(b, 1)?) } else { (z, day(a, 1)?) } }
    })
}

/// What was typed as a search; Err is what's wrong with it. `channel` is a
/// name here, still to be looked up.
pub fn parse(t: &str) -> Result<Query, String> {
    let mut q = Query::default();
    let mut words = String::new();
    let mut at = 0;
    for f in filters(t) {
        words += &t[at..f.name.start];
        at = f.value.end;
        let v = unquote(&t[f.value]).to_string();
        if v.is_empty() { return Err(format!("{}: needs a value", f.key)); }
        match f.key {
            "from" => q.from = v,
            "in" => q.channel = v.trim_start_matches('#').into(),
            "has" => { let l = v.to_lowercase(); if !HAS.iter().any(|h| h.0 == l) { return Err(format!("has:{v} isn’t a filter (use link, image, video, audio or file)")); } if !q.has.contains(&l) { q.has.push(l); } }
            k => {
                let (a, b) = dates(&v).ok_or(format!("{k}:{v} isn’t a date (use YYYY-MM-DD, a range like 2026-09-01..2026-09-30, today, yesterday, week or month)"))?;
                match k { "date" => (q.after, q.before) = (Some(a), Some(b)), "after" => q.after = Some(b), _ => q.before = Some(a) }
            }
        }
    }
    words += &t[at..];
    q.text = words.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(q)
}

/// The words and phrases to look for.
pub struct Want { all: Vec<String>, has: Vec<String> }
impl Want {
    pub fn new(q: &Query) -> Want {
        let mut all = vec![];
        for (i, piece) in q.text.split('"').enumerate() {
            let t = tokens(piece);
            if i % 2 == 1 && t.len() > 1 { all.push(format!(" {} ", t.join(" "))); } else { all.extend(t.into_iter().map(|w| format!(" {w} "))); }
        }
        Want { all, has: q.has.clone() }
    }
    pub fn finds(&self, m: &Msg) -> bool {
        if matches!(m.state, State::Locked | State::Broken) { return false; }
        for h in &self.has {
            let of = |k: &str| m.atts.iter().any(|a| a.mime.starts_with(k));
            if !match h.as_str() { "link" => { let t = m.text.to_lowercase(); t.contains("http://") || t.contains("https://") } "file" => !m.atts.is_empty(), "image" => of("image/"), "video" => of("video/"), _ => of("audio/") } { return false; }
        }
        if self.all.is_empty() { return true; }
        let t = format!("{}\n{}", m.text, m.atts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join("\n"));
        let t = format!(" {} ", tokens(&t).join(" "));
        self.all.iter().all(|w| t.contains(w))
    }
}

#[cfg(test)]
#[test]
fn searching() {
    let q = parse("hello from:\"a b\" has:image  wor\u{301}ld in:#gen date:2026-03-01..2026-03-31").unwrap();
    assert_eq!((q.text.as_str(), q.from.as_str(), q.channel.as_str(), q.has.len()), ("hello wor\u{301}ld", "a b", "gen", 1));
    assert!((30..=31).contains(&((q.before.unwrap() - q.after.unwrap()) / 86400)));
    assert!(parse("has:cheese").is_err() && parse("from:").is_err() && parse("date:2026-02-31").is_err() && parse("date:2026-13-01").is_err());
    let w = |t: &str| Want::new(&parse(t).unwrap());
    let m = Msg { text: "Héllo, the WORLD's end".into(), state: State::Ok, ..Default::default() };
    assert!(w("hello world").finds(&m) && w("\"the world\"").finds(&m) && !w("\"hello world\"").finds(&m) && !w("wor").finds(&m));
    assert!(!w("has:link").finds(&m) && !w("hello").finds(&Msg { state: State::Locked, ..m }));
    assert_eq!(filters("a from:x y:z has:").iter().map(|f| f.key).collect::<Vec<_>>(), ["from", "has"]);
}
