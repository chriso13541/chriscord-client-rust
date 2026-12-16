//! Bots you've made (bots.go, botproto.go): each has a key of its own and a
//! certificate yours signs. Its token is shown once and never kept.

use crate::account::Identity;
use crate::json::Json;
use crate::net::http::Http;
use crate::util::{b64url, hex, now, Res};
use crate::{account, crypto, jobj, prefs, util};

const PROTO: &str = "chriscord-bot-v1";
pub const PERMS: &[(i64, &str, &str)] = &[(1, "Send Messages", "Text"), (1 << 16, "Embed Links", "Text"), (2, "Attach Files", "Text"), (4, "Add Reactions", "Text"), (1 << 12, "Read Message History", "Text"), (128, "Pin Messages", "Text"), (8, "Manage Messages", "Text"), (16, "Connect", "Voice"), (1 << 17, "Speak", "Voice"), (1 << 23, "Listen", "Voice"), (1 << 18, "Video", "Voice"), (1 << 14, "Change Nickname", "Other"), (1 << 25, "Import Messages", "Other")];
pub const ASK: i64 = 1 | 1 << 16 | 4 | 1 << 12;
const NEVER: i64 = 1 << 8 | 1 << 24; // administrator, managing bots

fn path(slug: &str) -> std::path::PathBuf { prefs::account_dir(slug).join("bots.json") }
pub fn list(slug: &str) -> Res<Vec<Json>> {
    let Ok(s) = std::fs::read_to_string(path(slug)) else { return Ok(vec![]) };
    let mut v = Json::parse(&s).ok_or("bots.json is damaged")?.arr().to_vec();
    v.sort_by_key(|b| -b.get("cert").i("created"));
    Ok(v)
}
fn save(slug: &str, v: Vec<Json>) -> Res<()> { util::write_atomic(&path(slug), Json::Arr(v).pretty().as_bytes()) }

fn message(action: &str, fields: &[&str]) -> Vec<u8> { let mut m = format!("{PROTO}/{action}"); for f in fields { m.push('\0'); m += f; } m.into_bytes() }

/// What Go's json.Marshal gives for the certificate: its fields in order.
fn cert_json(c: &Json) -> String { jobj! { "v": c.i("v"), "bot_key": c.s("bot_key"), "name": c.s("name"), "description": c.s("description"), "maker_key": c.s("maker_key"), "created": c.i("created"), "sig": c.s("sig") }.to_string() }
pub fn add_link(b: &Json) -> String { format!("https://chriscord.app/addbot#{}", b64url(format!("{{\"cert\":{},\"permissions\":{}}}", cert_json(b.get("cert")), b.i("permissions")).as_bytes())) }

/// A new bot, and its token.
pub fn create(id: &Identity, name: &str, about: &str, perms: i64) -> Res<(Json, String)> {
    let (name, about) = (name.trim(), about.trim());
    if !(2..=32).contains(&name.chars().count()) || name.chars().any(char::is_control) { return Err("A bot's name is 2–32 characters".into()); }
    if about.chars().count() > 190 || about.contains('\0') { return Err("A bot's description is up to 190 characters".into()); }
    let mut seed: [u8; 32] = crypto::random_n();
    let (key, at) = (hex(&crypto::ed25519_public(&seed)), now());
    let sig = id.sign(&message("cert", &[&key, name, about, &id.id, &at.to_string()]));
    let cert = jobj! { "v": 1i64, "bot_key": key, "name": name, "description": about, "maker_key": &id.id, "created": at, "sig": sig };
    let token = format!("ccbot_1_{}", b64url(&[&seed[..], cert_json(&cert).as_bytes()].concat()));
    crypto::wipe(&mut seed);
    let b = jobj! { "cert": cert, "permissions": perms & !NEVER };
    let slug = &id.id[..16];
    let mut v = list(slug)?;
    v.push(b.clone());
    save(slug, v)?;
    Ok((b, token))
}

pub fn forget(slug: &str, key: &str) -> Res<()> {
    let mut v = list(slug)?;
    if v.iter().any(|b| b.get("cert").s("bot_key") == key && b.i("revoked_at") == 0) { return Err("revoke the bot first".into()); }
    v.retain(|b| b.get("cert").s("bot_key") != key);
    save(slug, v)
}

/// Stops a bot for good: marked here, then every saved server is told.
/// Gives how it went, in a sentence.
pub fn revoke(id: &Identity, key: &str) -> Res<String> {
    let slug = &id.id[..16];
    let mut v = list(slug)?;
    let at = now();
    let b = v.iter_mut().find(|b| b.get("cert").s("bot_key") == key).ok_or("that isn't one of your bots")?;
    if b.i("revoked_at") == 0 { b.set("revoked_at", at); }
    let name = b.get("cert").s("name");
    save(slug, v)?;
    let r = jobj! { "bot_key": key, "maker_key": &id.id, "at": at, "sig": id.sign(&message("revoke", &[key, &id.id, &at.to_string()])) };
    let (mut dropped, mut failed) = (0, vec![]);
    let asks: Vec<_> = account::servers(slug).into_iter().map(|s| { let r = r.clone(); (s.domain.clone(), std::thread::spawn(move || Http::new(&s.domain, "").json("POST", "/api/bots/revoke", Some(&r)))) }).collect();
    for (d, t) in asks { match t.join() { Ok(Ok(j)) => dropped += j.b("here") as usize, Ok(Err(e)) if matches!(e.status(), 404 | 405) => {} _ => failed.push(d) } }
    Ok(format!("{name} is revoked.{}{}", match dropped { 0 => String::new(), 1 => " One server dropped it.".into(), n => format!(" {n} servers dropped it.") },
        if failed.is_empty() { String::new() } else { format!(" Couldn't reach {} — it'll still work there until it's removed.", failed.join(", ")) }))
}
