//! Link previews, made by the app that sends the link (linkpreview.go): the
//! page is fetched from here when the message is sent, and its title,
//! description and a small picture go inside the encrypted message. Nobody
//! else fetches anything, and the server never sees the link.

use crate::json::Json;
use crate::net::http::{Http, Resp};
use crate::ui::Image;
use crate::{jobj, util};
use std::time::{Duration, Instant};

const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
const CRAWLER: &str = "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";

/// A web page or picture, following where it's moved to.
pub fn fetch(url: &str, agent: &str, until: Instant) -> Option<(String, Resp)> {
    let mut url = url.to_string();
    for _ in 0..6 {
        if Instant::now() > until { return None; }
        let (scheme, rest) = url.split_once("://")?;
        if scheme != "https" && scheme != "http" { return None; }
        let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let base = format!("{scheme}://{}", &rest[..cut]);
        let path = rest[cut..].split('#').next().unwrap_or("");
        let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        // (Anything that isn't plain ASCII is escaped, as browsers do.)
        let path: String = path.bytes().map(|b| if b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let mut h = Http::new(&base, "");
        h.extra = vec![("", agent.into()), ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".into()), ("Accept-Language", "en-US,en;q=0.9".into()), ("Connection", "close".into())];
        let r = h.raw("GET", &path, None).ok()?;
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) { url = join(&url, r.header("location"))?; continue; }
        return (r.status < 400).then_some((url, r));
    }
    None
}
/// An address as a page gives it, in full.
fn join(base: &str, u: &str) -> Option<String> {
    let u = u.trim();
    if u.is_empty() || u.starts_with("data:") { return None; }
    if u.starts_with("http://") || u.starts_with("https://") { return Some(u.into()); }
    let (scheme, rest) = base.split_once("://")?;
    if let Some(r) = u.strip_prefix("//") { return Some(format!("{scheme}://{r}")); }
    let host = rest.split(['/', '?', '#']).next()?;
    if u.starts_with('/') { return Some(format!("{scheme}://{host}{u}")); }
    let path = rest[host.len()..].split(['?', '#']).next()?;
    Some(format!("{scheme}://{host}{}/{u}", path.rsplit_once('/').map_or("", |p| p.0)))
}

/// `&amp;` and the like.
fn unescape(s: &str) -> String {
    let mut o = String::new();
    let mut r = s;
    while let Some(i) = r.find('&') {
        o += &r[..i];
        r = &r[i..];
        let end = r.char_indices().take(12).find(|c| c.1 == ';').map(|c| c.0);
        let c = end.and_then(|e| Some(match &r[1..e] { "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ', "ndash" => '–', "mdash" => '—', "hellip" => '…', "rsquo" => '’', "lsquo" => '‘', "rdquo" => '”', "ldquo" => '“', "middot" => '·', n => char::from_u32(if let Some(h) = n.strip_prefix("#x").or(n.strip_prefix("#X")) { u32::from_str_radix(h, 16).ok()? } else { n.strip_prefix('#')?.parse().ok()? })? }));
        match (c, end) { (Some(c), Some(e)) => { o.push(c); r = &r[e + 1..]; } _ => { o.push('&'); r = &r[1..]; } }
    }
    o + r
}
/// A tag's attributes.
fn attrs(tag: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut r = tag;
    while let Some(i) = r.find('=') {
        let k = r[..i].trim_end().rsplit(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_lowercase();
        let x = r[i + 1..].trim_start();
        let (val, rest) = match x.chars().next() { Some(q @ ('"' | '\'')) => { let e = x[1..].find(q).map_or(x.len(), |e| e + 1); (&x[1..e], x.get(e + 1..).unwrap_or("")) } _ => { let e = x.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(x.len()); (&x[..e], &x[e..]) } };
        v.push((k, unescape(val)));
        r = rest;
    }
    v
}
fn find_ci(h: &str, n: &str, from: usize) -> Option<usize> { h.as_bytes()[from..].windows(n.len()).position(|w| w.eq_ignore_ascii_case(n.as_bytes())).map(|i| i + from) }
fn tags<'a>(page: &'a str, name: &str) -> Vec<&'a str> {
    let mut v = vec![];
    let mut i = 0;
    while let Some(a) = find_ci(page, name, i) { let Some(e) = page[a..].find('>') else { break }; v.push(&page[a..a + e]); i = a + e; if v.len() > 400 { break; } }
    v
}
fn inside<'a>(page: &'a str, open: &str, close: &str) -> Option<&'a str> { let a = find_ci(page, open, 0)?; let b = a + page[a..].find('>')? + 1; Some(&page[b..find_ci(page, close, b)?]) }
fn clip(s: &str, n: usize) -> String { let s = s.split_whitespace().collect::<Vec<_>>().join(" "); if s.chars().count() <= n { s } else { s.chars().take(n - 1).collect::<String>().trim_end().to_string() + "…" } }

pub fn kind_of(url: &str) -> &'static str {
    let p = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
    match p.rsplit_once('.').map_or("", |p| p.1) { "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" => "image", "mp4" | "webm" | "mov" | "m4v" => "video", _ => "" }
}

/// Fetches a link's page and makes its preview, as it goes in a message.
pub fn make(url: &str) -> Option<Json> {
    let until = Instant::now() + Duration::from_secs(5);
    let kind = kind_of(url);
    if !kind.is_empty() { return Some(jobj! { "u": url, "k": kind }); }
    let mut best: Option<Json> = None;
    for agent in [BROWSER, CRAWLER] {
        let Some((at, r)) = fetch(url, agent, until) else { continue };
        let ct = r.ctype.to_lowercase();
        if ct.starts_with("image/") { return Some(jobj! { "u": url, "k": "image" }); }
        if ct.starts_with("video/") { return Some(jobj! { "u": url, "k": "video" }); }
        if !ct.is_empty() && !ct.contains("html") { return None; }
        let page = String::from_utf8_lossy(&r.body[..r.body.len().min(3 << 20)]).into_owned();
        let title = inside(&page, "<title", "</title").map(unescape).unwrap_or_default();
        let wall = title.to_lowercase();
        if ["robot check", "captcha", "are you a robot", "access denied", "attention required", "just a moment", "security check", "verify you are human", "unusual traffic"].iter().any(|w| wall.contains(w)) { continue; }
        let p = read(url, &at, &page, &title, until);
        let full = !p.s("t").is_empty() && !p.s("i").is_empty();
        let count = |j: &Json| ["t", "d", "i"].iter().filter(|k| !j.s(k).is_empty()).count() + 2 * !j.s("i").is_empty() as usize;
        if best.as_ref().is_none_or(|b| count(&p) > count(b)) { best = Some(p); }
        if full { break; }
    }
    best.filter(|b| ["t", "d", "i"].iter().any(|k| !b.s(k).is_empty()))
}

fn read(url: &str, at: &str, page: &str, title: &str, until: Instant) -> Json {
    let meta: Vec<(String, String)> = tags(page, "<meta").into_iter().filter_map(|t| { let a = attrs(t); let g = |k: &str| a.iter().find(|x| x.0 == k).map(|x| x.1.clone()); Some((g("property").or(g("name")).or(g("itemprop"))?.to_lowercase(), g("content")?)) }).collect();
    let get = |ks: &[&str]| ks.iter().find_map(|k| meta.iter().find(|m| m.0 == *k && !m.1.trim().is_empty()).map(|m| m.1.clone())).unwrap_or_default();
    let host = url.split("://").nth(1).unwrap_or("").split(['/', ':', '?']).next().unwrap_or("").to_lowercase();
    let or = |a: String, b: &str| if a.is_empty() { b.to_string() } else { a };
    let mut p = jobj! { "u": url };
    for (k, v) in [("t", clip(&or(get(&["og:title", "twitter:title"]), title), 200)), ("d", clip(&get(&["og:description", "twitter:description", "description"]), 400)), ("s", clip(&or(get(&["og:site_name"]), host.trim_start_matches("www.")), 80))] { if !v.is_empty() { p.set(k, v); } }
    let linked = tags(page, "<link").into_iter().map(attrs).find(|a| a.iter().any(|x| x.0 == "rel" && x.1.eq_ignore_ascii_case("image_src"))).and_then(|a| a.into_iter().find(|x| x.0 == "href").map(|x| x.1)).unwrap_or_default();
    for c in [get(&["og:image:secure_url", "og:image", "og:image:url"]), get(&["twitter:image", "twitter:image:src", "image"]), linked] {
        let Some(u) = join(at, &c) else { continue };
        if let Some(i) = fetch(&u, BROWSER, until).and_then(|r| thumbnail(&r.1.body)) { p.set("i", i); break; }
    }
    p
}

/// A page's picture, small, as a JPEG data: address.
fn thumbnail(d: &[u8]) -> Option<String> {
    let i = Image::decode(d, 480.0)?;
    if i.full.0 < 40 || i.full.1 < 40 { return None; } // a tracking dot, or an icon
    [80, 60, 40].into_iter().map(|q| i.jpeg(q)).find(|j| j.len() <= 60 << 10).map(|j| format!("data:image/jpeg;base64,{}", util::b64(&j)))
}

#[cfg(test)]
#[test]
fn pages() {
    let p = r#"<html><head><TITLE>A &amp; B</title><meta property="og:title" content='Tom &#39;s &quot;page&quot;'><meta content="Said so" name=description><meta property=og:site_name content="Site"></head>"#;
    let j = read("https://www.x.org/a/b", "https://www.x.org/a/b", p, "A & B", Instant::now());
    assert_eq!((j.s("t"), j.s("d"), j.s("s")), ("Tom 's \"page\"".into(), "Said so".into(), "Site".into()));
    assert_eq!(join("https://x.org/a/b?c", "d.png").unwrap(), "https://x.org/a/d.png");
    assert_eq!(join("https://x.org/a", "//y/z").unwrap(), "https://y/z");
    assert_eq!((kind_of("https://x/a.PNG?w=1"), kind_of("https://x/png")), ("image", ""));
}
