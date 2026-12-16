//! What text files are, code in colour, and Markdown taken apart. (Drawn by
//! textfile.rs.) Nothing in a file is run, opened or fetched by being looked at.

use super::gfx::{rgb, Col};
use std::ops::Range;

const TEXT: &str = " txt text md markdown log csv tsv json jsonc json5 ndjson js mjs cjs jsx ts tsx go rs c h cc cpp cxx hpp hh cs java kt kts py pyw rb php sh bash zsh fish ps1 psm1 bat cmd lua sql toml yaml yml xml html htm css scss sass less ini cfg conf config env properties diff patch swift dart r pl pm vue svelte gradle dockerfile makefile mk cmake gitignore gitattributes editorconfig srt vtt tex nix zig hs ml ex exs erl clj scala groovy asm s v sv vhd proto graphql gql rst adoc org ";
const PLAIN: &str = " txt text log md markdown csv tsv srt vtt rst adoc org tex diff patch ";
const HASH: &str = " py pyw rb sh bash zsh fish ps1 psm1 yaml yml toml ini cfg conf config env properties r pl pm dockerfile makefile mk cmake gitignore gitattributes editorconfig nix ex exs graphql gql ";
const DASH: &str = " sql lua hs elm ";
const MARKUP: &str = " html htm xml vue svelte ";
const WORDS: &str = " if else elif for while do switch case default break continue return function func fn def class struct enum interface impl trait type const let var mut static pub public private protected package import from export as use mod module namespace new delete try catch except finally throw throws raise async await yield go defer chan select map range in of is not and or lambda with match where self this super true false null nil None True False undefined void int float double bool boolean string char byte long short unsigned extern include define union goto sizeof typeof instanceof echo local then end fi done esac elseif unless until begin rescue ensure SELECT FROM WHERE INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE DROP ALTER JOIN LEFT RIGHT INNER OUTER ON GROUP BY ORDER LIMIT AS AND OR NOT NULL PRIMARY KEY INDEX ";
fn among(list: &str, w: &str) -> bool { !w.is_empty() && !w.contains(' ') && list.match_indices(w).any(|(i, _)| list.as_bytes()[i - 1] == b' ' && list.as_bytes()[i + w.len()] == b' ') }

/// A file name's ending (or all of it: Dockerfile, Makefile…).
pub fn ext(name: &str) -> String { let n = name.to_lowercase(); let n = n.rsplit('/').next().unwrap_or(""); n.rsplit('.').next().unwrap_or("").to_string() }
pub fn is_text(name: &str, mime: &str) -> bool {
    let m = mime.to_lowercase();
    among(TEXT, &ext(name)) || m.starts_with("text/") || ["json", "xml", "javascript", "x-sh", "x-yaml", "yaml", "toml", "x-toml", "sql"].iter().any(|t| m.strip_prefix("application/").is_some_and(|r| r.split(';').next() == Some(t)))
}
pub fn is_plain(ext: &str) -> bool { among(PLAIN, ext) }
pub fn is_md(ext: &str) -> bool { matches!(ext, "md" | "markdown") }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Word, Text, Note, Number, Tag }
impl Kind {
    pub fn colour(self) -> Col {
        let light = super::theme::light();
        rgb(match self { Kind::Word => if light { 0x7b30d0 } else { 0xc792ea }, Kind::Text => if light { 0x2e7d32 } else { 0xc3e88d }, Kind::Note => if light { 0x6a737d } else { 0x7f8c98 }, Kind::Number => if light { 0xc2410c } else { 0xf78c6c }, Kind::Tag => if light { 0x1d4ed8 } else { 0x82aaff } })
    }
}
/// A line of a file: what it says, with tabs as spaces, and its coloured
/// parts. A very long one's folded into several: which line of the file it
/// is (from 0), and how far into that it starts.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Line { pub text: String, pub marks: Vec<(Range<usize>, Kind)>, pub no: usize, pub at: usize }
/// The most that's set as one line: the time that takes grows with its square.
const FOLD: usize = 2000;

/// Comments, strings, numbers and keywords, for the usual languages.
fn tokens(t: &str, ext: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out = vec![];
    if is_plain(ext) { return out; }
    let (b, markup) = (t.as_bytes(), among(MARKUP, ext));
    let (hash, dash) = (among(HASH, ext), among(DASH, ext));
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let line_end = |i: usize| t[i..].find('\n').map_or(t.len(), |n| i + n);
    let mut i = 0;
    while i < b.len() {
        let (c, rest) = (b[i], &b[i..]);
        let until = |s: &str, from: usize| t.get(from..).and_then(|r| r.find(s)).map_or(t.len(), |n| from + n + s.len());
        let note = if markup { rest.starts_with(b"<!--").then(|| until("-->", i + 4)) } else if hash { (c == b'#').then(|| line_end(i)) } else if dash { rest.starts_with(b"--").then(|| line_end(i)) }
            else if rest.starts_with(b"//") { Some(line_end(i)) } else { rest.starts_with(b"/*").then(|| until("*/", i + 2)) };
        if let Some(e) = note { out.push((i..e, Kind::Note)); i = e; continue; }
        if matches!(c, b'"' | b'\'' | b'`') {
            let mut e = i + 1;
            while e < b.len() && b[e] != c && (b[e] != b'\n' || c == b'`') { e += if b[e] == b'\\' && c != b'`' && b.get(e + 1).is_some_and(|n| *n != b'\n') { 2 } else { 1 }; }
            e = (e + (e < b.len() && b[e] == c) as usize).min(b.len());
            while !t.is_char_boundary(e) { e += 1; }
            out.push((i..e, Kind::Text));
            i = e;
            continue;
        }
        let start = i == 0 || !word(b[i - 1]);
        if markup && c == b'<' {
            let mut e = i + 1 + (b.get(i + 1) == Some(&b'/')) as usize;
            if b.get(e).is_some_and(u8::is_ascii_alphabetic) { while e < b.len() && (word(b[e]) || matches!(b[e], b':' | b'-')) { e += 1; } out.push((i..e, Kind::Tag)); i = e; continue; }
        }
        if markup && (c == b'>' || rest.starts_with(b"/>")) { let n = if c == b'>' { 1 } else { 2 }; out.push((i..i + n, Kind::Tag)); i += n; continue; }
        if word(c) {
            let mut e = i;
            while e < b.len() && (word(b[e]) || b[e] == b'.' && c.is_ascii_digit() && b.get(e + 1).is_some_and(u8::is_ascii_digit)) { e += 1; }
            if start && c.is_ascii_digit() { out.push((i..e, Kind::Number)); } else if start && !markup && among(WORDS, &t[i..e]) { out.push((i..e, Kind::Word)); }
            i = e;
            continue;
        }
        i += 1;
    }
    out
}

/// A text's lines, coloured (a comment or string over several is cut up).
pub fn lines(t: &str, ext: &str) -> Vec<Line> {
    let mut toks = tokens(t, ext).into_iter().peekable();
    let mut out = vec![];
    let mut at = 0;
    let body = t.strip_suffix('\n').unwrap_or(t);
    for (no, l) in body.split('\n').enumerate() {
        let end = at + l.len();
        let mut marks = vec![];
        while let Some((r, k)) = toks.peek().cloned() {
            if r.start >= end.max(at + 1) { break; }
            let (a, b) = (r.start.max(at), r.end.min(end));
            if a < b { marks.push((a - at..b - at, k)); }
            if r.end > end { break; }
            toks.next();
        }
        fold(tabs(l, marks), no, &mut out);
        at = end + 1;
    }
    out
}
fn fold(mut l: Line, no: usize, out: &mut Vec<Line>) {
    l.no = no;
    if l.text.len() <= FOLD { return out.push(l); }
    let (mut at, mut m) = (0, 0);
    while at < l.text.len() {
        let mut end = (at + FOLD).min(l.text.len());
        while !l.text.is_char_boundary(end) { end -= 1; }
        let mut marks = vec![];
        while m < l.marks.len() && l.marks[m].0.start < end { let (r, k) = &l.marks[m]; let (a, b) = (r.start.max(at), r.end.min(end)); if a < b { marks.push((a - at..b - at, *k)); } if r.end > end { break; } m += 1; }
        out.push(Line { text: l.text[at..end].into(), marks, no, at });
        at = end;
    }
}
/// Tabs as the spaces to the next fourth column.
fn tabs(l: &str, mut marks: Vec<(Range<usize>, Kind)>) -> Line {
    if !l.contains('\t') { return Line { text: l.into(), marks, ..Default::default() }; }
    let (mut s, mut col) = (String::new(), 0);
    let mut to = vec![0; l.len() + 1];
    for (i, c) in l.char_indices() { to[i] = s.len(); if c == '\t' { let n = 4 - col % 4; s.extend(std::iter::repeat_n(' ', n)); col += n; } else { s.push(c); col += 1; } }
    to[l.len()] = s.len();
    for m in &mut marks { m.0 = to[m.0.start]..to[m.0.end]; }
    Line { text: s, marks, ..Default::default() }
}

// ── Markdown ─────────────────────────────────────────────────────────────────

/// What words are in: bold, slanted, struck out, code, a picture's name, where a link goes.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Look { pub bold: bool, pub slant: bool, pub gone: bool, pub code: bool, pub pic: bool, pub link: Option<String> }
/// A paragraph's words, and how parts of them look.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Words { pub text: String, pub looks: Vec<(Range<usize>, Look)> }
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(Words), /** How big, and the name links to it use. */ Head(u8, Words, String), Rule, Code(Vec<Line>), Quote(Vec<Block>),
    /// Each item: its number or bullet (or its box, ticked or not), and what's in it.
    List(Vec<(Item, Vec<Block>)>),
    /// Each row's cells, the first being the headings; and each column's side (l, c, r).
    Table(Vec<Vec<Words>>, Vec<u8>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Item { Dot, Number(u64), Box(bool) }

const DEPTH: usize = 10;
/// The most of a file that's set as Markdown at once.
const LONGEST: usize = 5000;

pub fn markdown(t: &str) -> Vec<Block> {
    let t = t.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    let mut names = std::collections::HashMap::new();
    blocks(&t.split('\n').map(String::from).collect::<Vec<_>>(), 0, &mut names)
}
fn indent(l: &str) -> usize { l.len() - l.trim_start_matches(' ').len() }
fn fence(l: &str) -> Option<(char, usize, String)> {
    if indent(l) > 3 { return None; }
    let t = l.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| (c, n, t[n..].split_whitespace().next().unwrap_or("").trim_matches('`').to_lowercase()))
}
fn rule(l: &str) -> bool { let t: String = l.chars().filter(|c| *c != ' ').collect(); indent(l) < 4 && t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t.trim_matches(c.chars().next().unwrap()).is_empty()) }
fn head(l: &str) -> Option<(u8, String)> {
    let t = l.trim_start();
    let n = t.chars().take_while(|c| *c == '#').count();
    if indent(l) > 3 || !(1..=6).contains(&n) || !(t.len() == n || t[n..].starts_with(' ')) { return None; }
    let s = t[n..].trim();
    let cut = s.trim_end_matches('#');
    Some((n as u8, if cut.is_empty() || cut.ends_with(' ') { cut.trim().into() } else { s.into() }))
}
fn quote(l: &str) -> Option<String> { let t = l.trim_start_matches(' '); (indent(l) < 4 && t.starts_with('>')).then(|| t[1..].strip_prefix(' ').unwrap_or(&t[1..]).into()) }
/// A list item's line: how far in, its number if it has one, where its words start, and them.
fn item(l: &str) -> Option<(usize, Option<u64>, usize, String)> {
    let (n, t) = (indent(l), l.trim_start_matches(' '));
    let d = t.bytes().take_while(u8::is_ascii_digit).count();
    let m = if t.starts_with(['-', '*', '+']) { 1 } else if (1..=9).contains(&d) && t[d..].starts_with(['.', ')']) { d + 1 } else { return None };
    let rest = &t[m..];
    if !rest.is_empty() && !rest.starts_with(' ') { return None; }
    let gap = indent(rest).clamp(1, 4);
    Some((n, t[..d].parse().ok(), n + m + gap, rest.trim_start().into()))
}
fn cells(l: &str) -> Vec<String> {
    let t = l.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = if t.ends_with("\\|") { t } else { t.strip_suffix('|').unwrap_or(t) };
    let mut v = vec![String::new()];
    let mut cs = t.chars().peekable();
    while let Some(c) = cs.next() { match c { '\\' if cs.peek() == Some(&'|') => { cs.next(); v.last_mut().unwrap().push('|'); } '|' => v.push(String::new()), c => v.last_mut().unwrap().push(c) } }
    v.into_iter().map(|c| c.trim().to_string()).collect()
}
fn table(l: &[String]) -> bool {
    l.len() > 1 && l[0].contains('|') && l[1].contains('-') && l[1].chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) && { let (a, b) = (cells(&l[0]), cells(&l[1])); a.len() == b.len() && b.iter().all(|c| c.trim_matches(':').chars().all(|c| c == '-') && c.contains('-')) }
}
fn starts(l: &[String]) -> bool {
    fence(&l[0]).is_some() || head(&l[0]).is_some() || rule(&l[0]) || quote(&l[0]).is_some() || table(l) || item(&l[0]).is_some_and(|i| i.0 < 4 && !i.3.is_empty() && i.1.is_none_or(|n| n == 1))
}
pub fn slug(t: &str) -> String { t.to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-')).collect::<String>().trim().replace(' ', "-") }

fn blocks(l: &[String], deep: usize, names: &mut std::collections::HashMap<String, usize>) -> Vec<Block> {
    if deep > DEPTH { return vec![Block::Para(Words { text: l.join("\n"), looks: vec![] })]; }
    let blank = |l: &String| l.trim().is_empty();
    let mut out = vec![];
    let mut heading = |n: u8, t: &str| { let w = words(t); let s = Some(slug(&w.text)).filter(|s| !s.is_empty()).unwrap_or("section".into()); let k = names.entry(s.clone()).or_insert(0); *k += 1; let s = if *k > 1 { format!("{s}-{}", *k - 1) } else { s }; Block::Head(n, w, s) };
    let mut i = 0;
    while i < l.len() {
        let line = &l[i];
        if blank(line) { i += 1; continue; }
        if indent(line) < 4 && line.trim_start().starts_with("<!--") { while i < l.len() && !l[i].contains("-->") { i += 1; } i += 1; continue; }
        if let Some((c, n, lang)) = fence(line) {
            let mut code = vec![];
            i += 1;
            while i < l.len() && !(indent(&l[i]) < 4 && { let t = l[i].trim(); t.len() >= n && t.chars().all(|x| x == c) }) { code.push(l[i].clone()); i += 1; }
            i += 1;
            let lang = match lang.as_str() { "javascript" => "js", "typescript" => "ts", "python" => "py", "golang" => "go", "rust" => "rs", "shell" | "console" | "zsh" => "sh", "yml" => "yaml", "powershell" => "ps1", "csharp" => "cs", "kotlin" => "kt", "c++" => "cpp", "jsonc" => "json", "" | "text" | "plaintext" => "txt", "markdown" => "md", o => o };
            out.push(Block::Code(lines(&code.join("\n"), lang)));
            continue;
        }
        if let Some((n, t)) = head(line) { out.push(heading(n, &t)); i += 1; continue; }
        if rule(line) { out.push(Block::Rule); i += 1; continue; }
        if quote(line).is_some() {
            let mut q = vec![];
            while i < l.len() && !blank(&l[i]) && (quote(&l[i]).is_some() || !q.is_empty() && !starts(&l[i..])) { q.push(quote(&l[i]).unwrap_or(l[i].clone())); i += 1; }
            out.push(Block::Quote(blocks(&q, deep + 1, &mut Default::default())));
            continue;
        }
        if table(&l[i..]) {
            let top: Vec<Words> = cells(line).iter().map(|c| words(c)).collect();
            let side = cells(&l[i + 1]).iter().map(|c| match (c.starts_with(':'), c.ends_with(':')) { (true, true) => b'c', (false, true) => b'r', _ => b'l' }).collect();
            let n = top.len();
            let mut rows = vec![top];
            i += 2;
            while i < l.len() && !blank(&l[i]) && fence(&l[i]).is_none() && head(&l[i]).is_none() && quote(&l[i]).is_none() { let mut r: Vec<Words> = cells(&l[i]).iter().map(|c| words(c)).collect(); r.resize(n, Words::default()); rows.push(r); i += 1; }
            out.push(Block::Table(rows, side));
            continue;
        }
        if let Some((base, num, ..)) = item(line).filter(|x| x.0 < 4) {
            let mut items: Vec<(Option<u64>, usize, Vec<String>)> = vec![];
            while i < l.len() {
                if blank(&l[i]) {
                    let mut k = i;
                    while k < l.len() && blank(&l[k]) { k += 1; }
                    let more = k < l.len() && (indent(&l[k]) >= base + 2 || !rule(&l[k]) && item(&l[k]).is_some_and(|x| x.0 < base + 2 && x.1.is_some() == num.is_some()));
                    if !more { break; }
                    for _ in i..k { if let Some(c) = items.last_mut() { c.2.push(String::new()); } }
                    i = k;
                    continue;
                }
                let (it, ind) = (item(&l[i]), indent(&l[i]));
                if rule(&l[i]) && ind < base + 2 { break; }
                if let Some((_, n, inner, rest)) = it.filter(|_| ind < base + 2) { if n.is_some() != num.is_some() { break; } items.push((n, inner, vec![rest])); i += 1; continue; }
                let Some(c) = items.last_mut() else { break };
                if ind >= base + 2 { let cut = ind.min(c.1); c.2.push(l[i][cut..].into()); i += 1; continue; }
                if !blank(&l[i - 1]) && fence(&l[i]).is_none() && head(&l[i]).is_none() && quote(&l[i]).is_none() { c.2.push(l[i].trim_start().into()); i += 1; continue; }
                break;
            }
            let first = items.first().and_then(|x| x.0).unwrap_or(1);
            out.push(Block::List(items.into_iter().enumerate().map(|(k, (n, _, mut v))| {
                let tick = if v[0].starts_with("[ ] ") { Some(false) } else if v[0].starts_with("[x] ") || v[0].starts_with("[X] ") { Some(true) } else { None };
                if tick.is_some() { v[0] = v[0][4..].trim_start().into(); }
                (match tick { Some(b) => Item::Box(b), None if n.is_some() => Item::Number(first + k as u64), None => Item::Dot }, blocks(&v, deep + 1, &mut Default::default()))
            }).collect()));
            continue;
        }
        if indent(line) >= 4 {
            let mut code = vec![];
            while i < l.len() && (indent(&l[i]) >= 4 || blank(&l[i]) && l.get(i + 1).is_some_and(|n| indent(n) >= 4 && !blank(n))) { code.push(l[i].get(4..).unwrap_or("").to_string()); i += 1; }
            out.push(Block::Code(code.into_iter().map(|text| Line { text, ..Default::default() }).collect()));
            continue;
        }
        let mut para = vec![line.trim_start().to_string()];
        i += 1;
        let mut big = 0;
        while i < l.len() && !blank(&l[i]) {
            let t = l[i].trim();
            if indent(&l[i]) < 4 && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-')) { big = if t.starts_with('=') { 1 } else { 2 }; i += 1; break; }
            if starts(&l[i..]) { break; }
            para.push(l[i].trim_start().to_string());
            i += 1;
        }
        out.push(if big > 0 { heading(big, &para.join(" ")) } else { Block::Para(words(para.join("\n").trim_end())) });
    }
    out
}

/// Only these go anywhere when clicked: the web, mail, and places in the file.
fn safe(u: &str) -> Option<String> {
    let u = u.trim();
    let u = u.strip_prefix('<').and_then(|u| u.strip_suffix('>')).unwrap_or(u);
    let l = u.to_lowercase();
    (!u.contains(char::is_whitespace) && (l.starts_with("https://") && u.len() > 8 || l.starts_with("http://") && u.len() > 7 || l.starts_with("mailto:") && u.len() > 7 || u.starts_with('#'))).then(|| u.into())
}
pub fn words(t: &str) -> Words {
    let mut w = Words::default();
    if t.len() > LONGEST { w.text = t.replace('\n', " "); return w; }
    inline(t, &Look::default(), &mut w, 0);
    w
}
fn push(w: &mut Words, t: &str, k: &Look) {
    if t.is_empty() { return; }
    let from = w.text.len();
    w.text.push_str(t);
    if *k == Look::default() { return; }
    match w.looks.last_mut() { Some(l) if l.0.end == from && l.1 == *k => l.0.end = w.text.len(), _ => w.looks.push((from..w.text.len(), k.clone())) }
}
/// `[words](where)`, from its bracket: the words, where, and where it ends.
fn link(t: &str) -> Option<(&str, &str, usize)> {
    let mut deep = 0;
    let close = t.char_indices().find(|(_, c)| { match c { '[' => deep += 1, ']' => deep -= 1, _ => {} } deep == 0 })?.0;
    let r = t[close + 1..].strip_prefix('(')?;
    let mut deep = 1;
    let end = r.char_indices().find(|(_, c)| { match c { '(' => deep += 1, ')' => deep -= 1, _ => {} } deep == 0 })?.0;
    let to = r[..end].trim();
    let to = to.split_once(" \"").or(to.split_once(" '")).map_or(to, |x| x.0).trim();
    Some((&t[1..close], to, close + 2 + end + 1))
}
fn inline(t: &str, k: &Look, w: &mut Words, deep: usize) {
    if deep > DEPTH { return push(w, t, k); }
    let b = t.as_bytes();
    let alnum = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let (mut i, mut from) = (0, 0);
    macro_rules! flush { () => { push(w, &t[from..i].replace('\n', " "), k) } }
    while i < b.len() {
        let rest = &t[i..];
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'\n') => { flush!(); push(w, "\n", k); i += 2; from = i; continue; }
            b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => { flush!(); push(w, &t[i + 1..i + 2], k); i += 2; from = i; continue; }
            b' ' if rest.trim_start_matches(' ').starts_with('\n') && rest.starts_with("  ") => { flush!(); push(w, "\n", k); i += rest.find('\n').unwrap() + 1; from = i; continue; }
            b'`' => {
                let n = rest.bytes().take_while(|c| *c == b'`').count();
                let mut at = n;
                let end = loop { let Some(p) = rest[at..].find('`') else { break None }; let m = rest[at + p..].bytes().take_while(|c| *c == b'`').count(); if m == n { break Some(at + p); } at += p + m; };
                if let Some(e) = end { flush!(); let c = rest[n..e].replace('\n', " "); let c = if c.len() > 2 && c.starts_with(' ') && c.ends_with(' ') && !c.trim().is_empty() { &c[1..c.len() - 1] } else { &c }; push(w, c, &Look { code: true, ..k.clone() }); i += e + n; from = i; } else { i += n; }
                continue;
            }
            b'!' if rest.starts_with("![") => if let Some((alt, to, n)) = link(&rest[1..]) {
                flush!();
                push(w, &if alt.trim().is_empty() { "Image".into() } else { format!("Image: {}", alt.trim()) }, &Look { pic: true, link: safe(to).filter(|u| !u.starts_with('#')).or(k.link.clone()), ..k.clone() });
                i += 1 + n; from = i; continue;
            },
            b'[' => if let Some((label, to, n)) = link(rest) { flush!(); inline(label, &Look { link: if k.link.is_some() { k.link.clone() } else { safe(to) }, ..k.clone() }, w, deep + 1); i += n; from = i; continue; },
            b'<' => if let Some(u) = rest.find('>').and_then(|e| safe(&rest[1..e]).map(|u| (u, e))).filter(|u| !u.0.starts_with('#')) { flush!(); push(w, &u.0, &Look { link: Some(u.0.clone()), ..k.clone() }); i += u.1 + 1; from = i; continue; },
            b'h' if k.link.is_none() && (rest.starts_with("http://") || rest.starts_with("https://")) && !alnum(t[..i].chars().next_back()) => if let Some((r, u)) = super::chat::find_links(rest).into_iter().next().filter(|l| l.0.start == 0) {
                let n = rest[..r.end].trim_end_matches(['*', '_', '~']).len();
                flush!(); push(w, &u[..n], &Look { link: Some(u[..n].into()), ..k.clone() }); i += n; from = i; continue;
            },
            c @ (b'*' | b'_' | b'~') => {
                let n = rest.bytes().take_while(|x| *x == c).count();
                let m = c as char;
                let inside = c == b'_' && alnum(t[..i].chars().next_back());
                let opens = rest[n..].starts_with(|c: char| !c.is_whitespace());
                let want: &[usize] = if c == b'~' { &[2] } else { &[3, 2, 1] };
                let hit = want.iter().filter(|x| **x <= n && opens && !inside).find_map(|&x| {
                    let mark = m.to_string().repeat(x);
                    let mut at = x;
                    loop {
                        let p = at + rest[at..].find(&mark)?;
                        let run = rest[p..].bytes().take_while(|x| *x == c).count();
                        let shut = p > x && !rest[..p].ends_with(char::is_whitespace) && !(c == b'_' && alnum(rest[p + x..].chars().next())) && (run == x || run >= 3 && x < run);
                        if shut { return Some((x, p + if run > x && x < 3 && rest[x..p].contains(m) { run - x } else { 0 })); }
                        at = p + run;
                    }
                });
                if let Some((x, e)) = hit {
                    flush!();
                    let mut l = k.clone();
                    if c == b'~' { l.gone = true; } else { l.bold |= x >= 2; l.slant |= x != 2; }
                    inline(&rest[x..e], &l, w, deep + 1);
                    i += e + x; from = i;
                } else { i += n; }
                continue;
            }
            _ => {}
        }
        i += rest.chars().next().unwrap().len_utf8();
    }
    flush!();
}

#[cfg(test)]
#[test]
fn colours() {
    let l = lines("let x = 5; // hi\n/* a\n\tb */ \"s\\\"t\" for\n\n", "rs");
    assert_eq!(l.len(), 4);
    let says = |i: usize| l[i].marks.iter().map(|(r, k)| (&l[i].text[r.clone()], *k)).collect::<Vec<_>>();
    assert_eq!(says(0), [("let", Kind::Word), ("5", Kind::Number), ("// hi", Kind::Note)]);
    assert_eq!(says(1), [("/* a", Kind::Note)]);
    assert_eq!(says(2), [("    b */", Kind::Note), ("\"s\\\"t\"", Kind::Text), ("for", Kind::Word)]);
    assert_eq!(lines("<a b=\"c\">é</a><!-- x", "html")[0].marks.iter().map(|m| m.1).collect::<Vec<_>>(), [Kind::Tag, Kind::Text, Kind::Tag, Kind::Tag, Kind::Tag, Kind::Note]);
    assert!(is_text("Makefile", "") && is_text("a.RS", "") && is_text("x", "text/plain; charset=utf-8") && !is_text("a.exe", "") && !is_text("", "") && !is_text("a b", ""));
    let l = lines(&format!("a\n{}\nb", "\"é\",1 ".repeat(1000)), "json");
    assert!(l.len() == 6 && l.iter().all(|l| l.text.len() <= FOLD) && l[5].no == 2 && l[2].no == 1 && l[2].at == l[1].text.len() && l[3].marks.len() > 400);
    for (t, e) in [("\"\\", "js"), ("'é\\é", "c"), ("`", "go"), ("/*", "c"), ("#", "py"), ("<", "xml"), ("", "rs"), ("\"abc\\\n x", "js")] { lines(t, e); }
}
#[cfg(test)]
#[test]
fn marks() {
    let b = markdown("# Top *x*\n\nOne **two** _three_ `four` [five](https://a.b/c_(d)) ~~six~~ [no](javascript:x)\nsame  \nnext\n\n- a\n  - b\n- [x] c\n\n1. q\n2. w\n\n> said\n\n| A | B |\n|:-:|--:|\n| 1 | 2\\|3 |\n\n```rust\nlet x\n```\n---\nTop x\n=====\n");
    let Block::Head(1, h, s) = &b[0] else { panic!("{b:?}") };
    assert_eq!((h.text.as_str(), s.as_str()), ("Top x", "top-x"));
    let Block::Para(p) = &b[1] else { panic!() };
    assert_eq!(p.text, "One two three four five six no same\nnext");
    let of = |t: &str| p.looks.iter().find(|l| &p.text[l.0.clone()] == t).map(|l| l.1.clone()).unwrap_or_default();
    assert!(of("two").bold && of("three").slant && of("four").code && of("six").gone && of("no") == Look::default());
    assert_eq!(of("five").link.as_deref(), Some("https://a.b/c_(d)"));
    let Block::List(l) = &b[2] else { panic!() };
    assert!(l.len() == 2 && l[1].0 == Item::Box(true) && matches!(&l[0].1[1], Block::List(i) if i.len() == 1));
    assert!(matches!(&b[3], Block::List(i) if i[1].0 == Item::Number(2)) && matches!(&b[4], Block::Quote(_)));
    let Block::Table(r, side) = &b[5] else { panic!() };
    assert_eq!((r[1][1].text.as_str(), side.as_slice()), ("2|3", &b"cr"[..]));
    assert!(matches!(&b[6], Block::Code(c) if c[0].marks.len() == 1) && b[7] == Block::Rule && matches!(&b[8], Block::Head(1, _, s) if s == "top-x-1"));
    let w = words("***both*** a*b*c snake_case_name **bold *and* more** 2 * 3 * 4 ![p](http://x/y.png) <https://e.f> https://g.h/i.");
    let says = |f: fn(&Look) -> bool| w.looks.iter().filter(|l| f(&l.1)).map(|l| &w.text[l.0.clone()]).collect::<Vec<_>>();
    assert_eq!(says(|l| l.bold && l.slant), ["both", "and"]);
    assert_eq!(says(|l| l.slant && !l.bold), ["b"]);
    assert_eq!(says(|l| l.link.is_some()), ["Image: p", "https://e.f", "https://g.h/i"]);
    assert!(w.text.contains("snake_case_name") && w.text.contains("2 * 3 * 4"));
    // Anything at all goes in, and comes out in reasonable time.
    for t in ["*".repeat(4000), "[".repeat(4000), "_a".repeat(2000), "> ".repeat(3000), "- ".repeat(2000), "`".repeat(4999), "|-\n".repeat(900), "**a ".repeat(1200), "é*é_é[é](é".into()] { markdown(&t); }
}
