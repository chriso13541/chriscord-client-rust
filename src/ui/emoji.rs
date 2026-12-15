//! Emoji: the list, the picker, and the server's own ones in messages.
//!
//! A server emoji travels as a token, <:name:id> (<a:name:id> if animated),
//! and as "c:<id>" in reactions: by id, so renaming one breaks nothing. In
//! the boxes you type in it's :name:.

use super::*;
use std::sync::OnceLock;

/// A spot in shown text that a picture goes on top of.
/// How big OpenMoji's square is against the font's size: an emoji to fill
/// a box of n pixels is set at n / EM.
pub const EM: f64 = 1320.0 / 1024.0;
pub const GAP: char = '\u{fffc}';
const RECENT: usize = 27;
const CELL: f64 = 42.0;

pub struct Group { label: &'static str, icon: &'static str, list: Vec<(&'static str, &'static str, &'static str)> }

fn groups() -> &'static [Group] {
    static G: OnceLock<Vec<Group>> = OnceLock::new();
    G.get_or_init(|| {
        let mut g: Vec<Group> = vec![];
        for l in include_str!("../../assets/emoji.txt").lines().filter(|l| !l.starts_with('#')) {
            let mut f = l.split('\t');
            let (a, b, c) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
            if let Some(label) = a.strip_prefix('>') { g.push(Group { label, icon: b, list: vec![] }); } else if let Some(g) = g.last_mut() { g.list.push((a, b, c)); }
        }
        g
    })
}
/// The emoji a name is for.
pub fn named(n: &str) -> Option<&'static str> { groups().iter().flat_map(|g| &g.list).find(|x| x.1.eq_ignore_ascii_case(n)).map(|x| x.0) }
fn name_of(e: &str) -> Option<&'static str> { groups().iter().flat_map(|g| &g.list).find(|x| x.0 == e).map(|x| x.1) }

/// A token at the start of `t`: (its length, its kind, name, id). The kind is
/// "" or "a" for an emoji, "s" for a sticker.
fn token(t: &str) -> Option<(usize, &str, &str, &str)> {
    let (kind, rest) = t.strip_prefix('<')?.split_once(':')?;
    if !matches!(kind, "" | "a" | "s") { return None; }
    let end = rest.find('>')?;
    let (name, id) = rest[..end].rsplit_once(':')?;
    let ok = if kind == "s" { !name.is_empty() && !name.contains('\n') } else { (2..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') };
    (ok && id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).then_some((kind.len() + end + 3, kind, name, id))
}

/// Goes through a text's tokens, putting what `f` gives in their place.
fn swap_tokens(t: &str, mut f: impl FnMut(&mut String, &str, &str, &str)) -> String {
    let (mut out, mut i) = (String::with_capacity(t.len()), 0);
    while let Some(at) = t[i..].find('<').map(|a| a + i) {
        out.push_str(&t[i..at]);
        match token(&t[at..]) { Some((n, kind, name, id)) => { f(&mut out, kind, name, id); i = at + n; } None => { out.push('<'); i = at + 1; } }
    }
    out.push_str(&t[i..]);
    out
}

impl App {
    /// What a reaction's emoji is called.
    pub fn emoji_said(&self, e: &str) -> String {
        if let Some(id) = e.strip_prefix("c:") { return self.custom(id).map_or("a deleted emoji".into(), |c| format!(":{}:", c.name)); }
        name_of(e).or_else(|| groups().iter().flat_map(|g| &g.list).find(|x| x.0.replace('\u{fe0f}', "") == e.replace('\u{fe0f}', "")).map(|x| x.1)).map_or(e.into(), |n| format!(":{n}:"))
    }
    fn custom(&self, id: &str) -> Option<&Emoji> { self.emoji.iter().find(|e| e.id.eq_ignore_ascii_case(id)) }

    /// The stickers in a message, and what's left of it without them.
    pub fn stickers_in(&self, t: &str) -> (String, Vec<(String, String)>) {
        if !t.contains("<s:") { return (t.into(), vec![]); }
        let mut v = vec![];
        let s = swap_tokens(t, |o, kind, name, id| if kind == "s" { v.push((name.to_string(), id.to_lowercase())); } else { o.push_str(&format!("<{kind}:{name}:{id}>")) });
        (if v.is_empty() { s } else { s.trim().to_string() }, v)
    }
    /// A message's text as shown: each server emoji that's here becomes a
    /// gap, and where the gaps are.
    pub fn with_gaps(&self, t: &str) -> (String, Vec<(usize, String)>) {
        let mut gaps = vec![];
        if !t.contains('<') { return (t.into(), gaps); }
        let s = swap_tokens(t, |o, kind, name, id| match self.custom(id) {
            _ if kind == "s" => o.push_str(&format!("(sticker: {name})")),
            Some(e) if !matches!(self.emoji_pics.get(&e.id), Some(Pic::Failed)) => { gaps.push((o.len(), e.id.clone())); o.push(GAP); }
            _ => o.push_str(&format!(":{name}:")),
        });
        (s, gaps)
    }
    /// The same in plain words, for copying, editing and one-line previews.
    pub fn plain(&self, t: &str) -> String { swap_tokens(t, |o, kind, name, id| if kind == "s" { o.push_str(&format!("(sticker: {name})")) } else { let n = self.custom(id).map_or(name, |e| &e.name); o.push_str(&format!(":{n}:")) }) }

    /// What you typed, with :name: made into a token for each server emoji.
    pub fn tokens(&self, t: &str) -> String {
        if self.emoji.is_empty() { return t.into(); }
        let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let (mut out, mut i) = (String::new(), 0);
        while let Some(at) = t[i..].find(':').map(|a| a + i) {
            out.push_str(&t[i..at]);
            let before = t[..at].chars().next_back();
            let name = t[at + 1..].split(':').next().unwrap_or("");
            let end = at + 2 + name.len();
            let e = (end <= t.len() && !word(before) && before != Some('<') && !word(t[end..].chars().next())).then(|| self.emoji.iter().find(|e| !e.hidden && e.name.eq_ignore_ascii_case(name))).flatten();
            match e { Some(e) => { out.push_str(&format!("<{}:{}:{}>", if e.animated { "a" } else { "" }, e.name, e.id)); i = end; } None => { out.push(':'); i = at + 1; } }
        }
        out.push_str(&t[i..]);
        out
    }

    /// A server emoji's picture in a square; asks for it the first time.
    pub fn emoji_picture(&mut self, id: &str, at: Rect) {
        match self.emoji_pics.remove(id) {
            Some(Pic::Got(i)) => { let hot = self.hot(at); self.animate(&format!("emoji:{id}"), &i, hot); let k = (at.w / i.w).min(at.h / i.h); let (w, h) = (i.w * k, i.h * k); self.g.image(&i, r(at.mid().0 - w / 2.0, at.mid().1 - h / 2.0, w, h), 0.0, 1.0); self.emoji_pics.insert(id.into(), Pic::Got(i)); }
            Some(p) => { self.emoji_pics.insert(id.into(), p); }
            None => { self.emoji_pics.insert(id.into(), Pic::Asked); self.send(Cmd::EmojiPicture(id.into())); }
        }
    }

    /// An emoji by its key (the character, or c:<id>) in a square.
    pub fn emoji_key(&mut self, key: &str, at: Rect) {
        if let Some(id) = key.strip_prefix("c:") { return self.emoji_picture(id, at.grow(-1.0)); }
        self.g.centre(key, at, st(at.h / EM, 400), strong());
    }

    // ── The picker ───────────────────────────────────────────────────────────

    pub fn open_picker(&mut self, reaction: Option<String>) {
        self.dialog = Some(Dialog::Emoji(reaction, self.mouse));
        self.picker_scroll = 0.0;
        self.field(Box_::Find).take();
        self.focus(Some(Box_::Find));
    }

    /// What's in the picker now: each section's rail mark, title and keys.
    fn sections(&self) -> Vec<(String, String, Vec<String>)> {
        let q = self.boxes[&Box_::Find].text.trim().to_lowercase();
        let custom = |e: &&Emoji| !e.hidden;
        if !q.is_empty() {
            let words: Vec<&str> = q.split_whitespace().collect();
            let fits = |name: &str, tags: &str| { let h = format!("{name} {} {tags}", name.replace('_', " ")).to_lowercase(); words.iter().all(|w| h.contains(w)) };
            let mut v: Vec<String> = self.emoji.iter().filter(custom).filter(|e| fits(&e.name, "")).map(|e| format!("c:{}", e.id)).collect();
            v.extend(groups().iter().flat_map(|g| &g.list).filter(|e| fits(e.1, e.2)).take(300).map(|e| e.0.to_string()));
            return if v.is_empty() { vec![] } else { vec![(String::new(), "Results".into(), v)] };
        }
        let mut s = vec![];
        let recent: Vec<String> = self.recent.iter().filter(|k| k.strip_prefix("c:").is_none_or(|id| self.custom(id).is_some_and(|e| !e.hidden))).cloned().collect();
        if !recent.is_empty() { s.push(("schedule".into(), "Frequently Used".into(), recent)); }
        let own: Vec<String> = self.emoji.iter().filter(custom).map(|e| format!("c:{}", e.id)).collect();
        if !own.is_empty() { s.push((own[0].clone(), self.name.clone(), own)); }
        s.extend(groups().iter().map(|g| (g.icon.to_string(), g.label.to_string(), g.list.iter().map(|e| e.0.to_string()).collect())));
        s
    }

    pub fn paint_picker(&mut self, all: Rect, reaction: &Option<String>, from: (f64, f64)) {
        self.hit(all, Act::CloseDialog, Cursor::Arrow, "");
        let (w, h) = (424f64.min(all.w - 16.0), 440f64.min(all.h - 90.0));
        let b = if reaction.is_some() {
            let x = if from.0 - w - 24.0 > all.x { from.0 - w - 24.0 } else { from.0 + 24.0 };
            r(x.clamp(all.x + 8.0, all.right() - w - 8.0), (from.1 - 14.0).clamp(all.y + 8.0, all.bottom() - h - 8.0), w, h)
        } else { r(self.box_at.0 - w, self.box_at.1 - 8.0 - h, w, h) };
        let b = r(b.x.floor().max(all.x + 8.0), b.y.floor().max(all.y + 8.0), b.w, b.h);
        for i in 1..6 { self.g.round(r(b.x, b.y + 4.0, b.w, b.h).grow(i as f64 * 2.5), 10.0 + i as f64 * 2.5, 0x00000012); }
        self.g.round(b, 10.0, bg2());
        self.hit(b, Act::None, Cursor::Arrow, "");

        let s = r(b.x + 11.0, b.y + 11.0, b.w - 22.0, 35.0);
        self.g.round(s, 6.0, bg1());
        self.g.border(s, 6.0, 1.0, if self.focus == Some(Box_::Find) { accent() } else { line() });
        let (f, c) = (self.focus == Some(Box_::Find), self.caret());
        self.boxes[&Box_::Find].draw(&self.g, r(s.x + 11.0, s.y, s.w - 22.0, s.h), st(14.08, 400), 0.0, "Find the perfect emoji", f, c);
        self.hit(s, Act::Focus(Box_::Find), Cursor::Text, "");

        let sections = self.sections();
        let top = b.y + 57.0;
        let body = r(b.x + 45.0, top, b.w - 46.0, b.h - 57.0 - 57.0);
        let rail = r(b.x + 1.0, top, 44.0, body.h);
        self.g.rect(r(b.x, top - 1.0, b.w, 1.0), line());
        self.g.rect(rail, bg1());

        // The sections, only what's in view drawn.
        let cols = ((body.w - 16.0 + 2.0) / CELL).floor().max(1.0) as usize;
        let tall = |n: usize| 28.0 + n.div_ceil(cols) as f64 * CELL;
        let total: f64 = sections.iter().map(|s| tall(s.2.len())).sum::<f64>() + 8.0;
        self.picker_scroll = self.picker_scroll.min(total - body.h).max(0.0);
        self.g.push(body);
        let (mut y, mut on, mut over) = (body.y - self.picker_scroll, 0, None);
        if sections.is_empty() { self.g.centre("No emoji match that.", r(body.x, body.y, body.w, 110.0), st(13.6, 400), muted()); }
        for (i, (_, title, keys)) in sections.iter().enumerate() {
            let h = tall(keys.len());
            if y <= body.y + 4.0 { on = i; }
            if y < body.bottom() && y + h > body.y {
                for (j, key) in keys.iter().enumerate() {
                    let c = r(body.x + 8.0 + (j % cols) as f64 * CELL, y + 28.0 + (j / cols) as f64 * CELL, 40.0, 40.0);
                    if c.bottom() < body.y + 28.0 { continue; }
                    if c.y > body.bottom() { break; }
                    // Under the title, which stays put at the top.
                    if self.hot(c) && self.mouse.1 > body.y + 28.0 { self.g.round(c, 6.0, bg3()); over = Some(key.clone()); }
                    self.emoji_key(key, c.grow(-4.0));
                    self.hit(c, Act::PickEmoji(key.clone()), Cursor::Hand, "");
                }
                let ty = y.max(body.y).min(y + h - 28.0);
                let t = r(body.x, ty, body.w, 28.0);
                self.g.rect(t, bg2());
                self.hit(t, Act::None, Cursor::Arrow, "");
                self.g.textc(&title.to_uppercase(), body.x + 12.0, ty + 15.0, st(11.52, 800).spacing(0.35).max(body.w - 24.0), muted());
            }
            y += h;
        }
        if total > body.h { let th = (body.h * body.h / total).max(28.0); self.g.round(r(body.right() - 6.0, body.y + (body.h - th) * self.picker_scroll / (total - body.h), 6.0, th), 3.0, bg3()); }
        self.g.pop();

        if sections.len() > 1 {
            let step = ((rail.h - 12.0) / sections.len() as f64).min(34.0);
            let mut at = 0.0;
            for (i, (mark, _, keys)) in sections.iter().enumerate() {
                let c = r(rail.x + 6.0, rail.y + 6.0 + step * i as f64, 32.0, step - 2.0);
                let hot = self.hot(c);
                if hot || on == i { self.g.round(c, 6.0, bg3()); }
                if mark == "schedule" { self.g.icon(mark, c.mid().0 - 10.0, c.mid().1 - 10.0, 20.0, if hot || on == i { ink() } else { muted() }); } else {
                    let q = (step - 6.0).min(24.0);
                    self.emoji_key(mark, r(c.mid().0 - q / 2.0, c.mid().1 - q / 2.0, q, q));
                    if !hot && on != i { self.g.round(c, 6.0, fade(bg1(), 0.45)); }
                }
                self.hit(c, Act::PickerTo(at as i64), Cursor::Hand, "");
                at += tall(keys.len());
            }
        }

        let foot = r(b.x + 1.0, b.bottom() - 57.0, b.w - 2.0, 56.0);
        self.g.corners(foot, [0.0, 0.0, 9.0, 9.0], bg1());
        self.g.rect(r(foot.x, foot.y, foot.w, 1.0), line());
        let name = match &over {
            Some(k) => { self.emoji_key(k, r(foot.x + 11.0, foot.y + 8.0, 40.0, 40.0)); format!(":{}:", k.strip_prefix("c:").map_or_else(|| name_of(k).unwrap_or("emoji"), |id| self.custom(id).map_or("emoji", |e| &e.name))) }
            None => "Pick an emoji…".into(),
        };
        let credit = self.g.layout("Emoji by OpenMoji · CC BY-SA 4.0", st(10.88, 400), &[]);
        self.g.draw(&credit, foot.right() - 12.0 - credit.w, foot.mid().1 - credit.h / 2.0, muted());
        self.g.textc(&name, foot.x + 61.0, foot.mid().1, st(13.6, 700).max(foot.w - 85.0 - credit.w), strong());
        self.hit(r(foot.right() - 12.0 - credit.w, foot.y, credit.w, foot.h), Act::Link("https://openmoji.org".into()), Cursor::Hand, "");
        self.g.border(b, 10.0, 1.0, line());
    }

    /// Enter in the search box takes the first one found.
    /// Emoji for what's typed after a ":": the server's own first, then
    /// whole names, beginnings and words in them. (Its name, its key.)
    pub fn emoji_like(&self, q: &str) -> Vec<(String, String)> {
        let rank = |n: &str| if n == q { 0 } else if n.starts_with(q) { 1 } else if n.contains(&format!("_{q}")) { 2 } else { 3 };
        let mut own: Vec<&Emoji> = self.emoji.iter().filter(|e| !e.hidden && e.name.to_lowercase().contains(q)).collect();
        own.sort_by_key(|e| (rank(&e.name.to_lowercase()), e.name.len()));
        let mut all: Vec<(u8, usize, &str, &str)> = groups().iter().flat_map(|g| &g.list).map(|e| (rank(e.1), e.1.len(), e.1, e.0)).filter(|e| e.0 < 3).collect();
        all.sort();
        own.into_iter().map(|e| (e.name.clone(), format!("c:{}", e.id))).chain(all.into_iter().map(|e| (e.2.to_string(), e.3.to_string()))).take(8).collect()
    }
    /// Keeps it among the ones used lately.
    pub fn note_emoji(&mut self, key: &str) { self.recent.retain(|k| k != key); self.recent.insert(0, key.into()); self.recent.truncate(RECENT); self.save_prefs(); }

    pub fn first_emoji(&self) -> Option<String> { self.sections().first().and_then(|s| s.2.first()).cloned() }

    pub fn pick_emoji(&mut self, key: String) {
        let Some(Dialog::Emoji(to, _)) = &self.dialog else { return };
        let (to, keep) = (to.clone(), self.mods.shift); // with shift it stays open for more
        self.note_emoji(&key);
        if to.as_deref() == Some("status") {
            if key.starts_with("c:") { return self.toast("Server emoji can’t go in a status (it’s shown on all your servers) — pick a standard one."); }
            self.x.custom.0 = key;
            self.dialog = Some(Dialog::Custom);
            return self.focus(Some(Box_::S("custom")));
        }
        match to {
            Some(id) => {
                let mine = self.msg(&id).and_then(|m| m.reactions.iter().find(|r| r.0 == key)).is_some_and(|r| r.2.contains(&self.me));
                if !mine { self.send(Cmd::React { id, emoji: key, on: true }); }
            }
            None => {
                let t = match key.strip_prefix("c:") { Some(id) => format!(":{}:", self.custom(id).map_or("", |e| &e.name)), None => key };
                // :name: needs a space before it if it'd touch a word.
                let f = self.field(Box_::Compose);
                let t = if t.starts_with(':') && f.before().is_some_and(|c| c.is_alphanumeric() || c == '_') { format!(" {t}") } else { t };
                f.insert(&t);
                self.typed_in(Box_::Compose);
            }
        }
        if !keep { self.dialog = None; self.focus(Some(Box_::Compose)); }
    }
}

#[cfg(test)]
#[test]
fn tokens_and_list() {
    let id = "0123abcd-0123-4567-89ab-0123456789ab";
    let see = |t: &str| swap_tokens(t, |o, k, n, _| o.push_str(&format!("[{k}|{n}]")));
    assert_eq!(see(&format!("a <:ok_hand:{id}> b <a:yay:{id}><s:My sticker: 2:{id}>")), "a [|ok_hand] b [a|yay][s|My sticker: 2]");
    for t in ["<", "<:x:1>", "a < b > c", "<:é:>", "<<:>>", &format!("<:bad name:{id}>")] { assert_eq!(see(t), t); }
    assert!(groups().len() == 9 && groups().iter().map(|g| g.list.len()).sum::<usize>() > 1900 && name_of("🦀") == Some("crab"));
}
