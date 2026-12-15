//! Plugins (programs the server runs) in the window: their icons in the
//! header, the tray behind the puzzle piece, each one's panel, and their
//! answers. A plugin only describes its panel; the app draws it.

use super::suggest::title;
use super::*;

/// A plugin's answer, or the command that's just gone to it.
pub struct Said { pub plugin: String, pub text: String, pub error: bool, pub pending: bool, pub panel: bool, pub at: Instant }
const BOX: Box_ = Box_::S("plugin-box");

fn clock(ms: i64) -> String { let s = (ms / 1000).max(0); if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

impl App {
    pub fn plugin(&self, id: &str) -> Json { self.x.plugins.iter().find(|p| p.get("id").str() == id).cloned().unwrap_or_default() }
    pub fn plugin_of(&self, user: &str) -> Option<&Json> { self.x.plugins.iter().find(|p| !user.is_empty() && p.get("username").str() == user) }
    pub fn got_plugins(&mut self, j: Json) {
        // When each panel arrived: its progress bar runs on from then.
        for p in j.arr() { for x in p.get("panels").arr() {
            let k = format!("{}\0{}", p.s("id"), x.s("board_id"));
            let t = x.get("panel").to_string();
            if self.x.panels_at.get(&k).is_none_or(|o| o.0 != t) { self.x.panels_at.insert(k, (t, Instant::now())); }
        } }
        self.x.plugins = j.arr().to_vec();
        self.suggest();
    }
    /// The panel to show: one about a channel, else the one for everyone.
    fn panel_of(&self, p: &Json) -> Option<(String, Json, Instant)> {
        let v = p.get("panels").arr();
        let mine = v.iter().find(|x| self.voice.get(x.get("board_id").str()).is_some_and(|u| u.contains(&self.me)));
        let x = mine.or(v.iter().find(|x| !x.get("board_id").str().is_empty())).or(v.first())?;
        let at = self.x.panels_at.get(&format!("{}\0{}", p.s("id"), x.s("board_id"))).map_or(Instant::now(), |a| a.1);
        Some((x.s("board_id"), x.get("panel").clone(), at))
    }
    fn pins_key(&self) -> String { crate::net::host_port(&self.domain) }
    fn pinned(&self, p: &Json) -> bool { let v = self.prefs.get("plugin_pins").get(&self.pins_key()).get(p.get("id").str()); if v.is_null() { !p.get("panel").is_null() } else { *v == Json::Bool(true) } }

    pub fn plugin_icon(&mut self, p: &Json, a: Rect) {
        let (id, d) = (p.s("id"), p.s("icon"));
        if !d.is_empty() {
            let key = format!("plugin:{id}:{}", d.len());
            if !self.x.icons.contains_key(&key) { let i = super::settings::data_url(&d).and_then(|d| Image::decode(&d, 96.0)); self.x.icons.insert(key.clone(), i.map_or(Pic::Failed, Pic::Got)); }
            if let Some(Pic::Got(i)) = self.x.icons.get(&key) { return self.g.image(i, a, a.w / 2.0, 1.0); }
        }
        let n = if p.s("username").is_empty() { title(p) } else { p.s("username") };
        self.avatar(&n, a.x, a.y, a.w, a.w * 0.48, 1.0);
    }

    /// The header's plugin buttons, ending at `x`; gives where they start.
    pub fn plugin_bar(&mut self, right: f64, cy: f64) -> f64 {
        if self.x.plugins.is_empty() { return right; }
        let open = if let Some(Dialog::Plugin(id)) = &self.dialog { id.clone() } else { String::new() };
        let mut x = right - 32.0;
        self.tool("extension", r(x, cy - 14.0, 32.0, 28.0), 20.0, if open == "@tray" { accent() } else { muted() }, Act::Plugin("@tray".into()), "Plugins");
        self.x.plugin_at = x + 32.0;
        let show: Vec<Json> = self.x.plugins.iter().filter(|p| !p.get("panel").is_null() && !p.b("blocked") && self.pinned(p)).take(5).cloned().collect();
        for p in show.iter().rev() {
            x -= 34.0;
            let b = r(x, cy - 14.0, 32.0, 28.0);
            if self.hot(b) || open == p.s("id") { self.g.round(b, 4.0, bg3()); }
            self.plugin_icon(p, r(b.x + 6.0, b.y + 4.0, 20.0, 20.0));
            let live = p.get("panels").arr().iter().any(|x| !x.get("board_id").str().is_empty());
            if live || !p.b("connected") { self.g.circle(b.right() - 7.0, b.bottom() - 6.0, 5.0, bg0()); self.g.circle(b.right() - 7.0, b.bottom() - 6.0, 3.5, if p.b("connected") { GREEN } else { muted() }); }
            self.hit(b, Act::Plugin(p.s("id")), Cursor::Hand, "");
        }
        x
    }

    pub fn paint_plugin(&mut self, id: &str, a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        let w = 340f64.min(a.w - 16.0);
        let at = r((self.x.plugin_at - w).max(a.x + 8.0).floor(), a.y + 48.0, w, 0.0);
        let most = a.h - 64.0;
        // Once to see how tall it is, once for real.
        let h = self.plugin_pop(id, at, most, false).min(most);
        let b = r(at.x, at.y, w, h);
        self.shadow(b, 10.0);
        self.g.round(b, 10.0, bg1());
        self.g.border(b, 10.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.push_round(b.grow(-1.0), 9.0);
        self.plugin_pop(id, at, most, true);
        self.g.pop();
    }

    fn plugin_pop(&mut self, id: &str, a: Rect, most: f64, on: bool) -> f64 {
        let (x, w) = (a.x + 14.0, a.w - 28.0);
        let mut y = a.y + 12.0;
        let small = |s: &App, t: &str, y: &mut f64, col: Col, on: bool| { let l = s.g.layout(t, st(12.0, 400).wrap(w, 16.8), &[]); if on { s.g.draw(&l, x, *y, col); } *y += l.h; };
        if id == "@tray" {
            if on { let t = self.g.textc("Plugins", x, y + 11.0, st(14.4, 700), strong()); self.g.textc("run by this server", x + t + 8.0, y + 11.0, st(12.5, 400), muted()); }
            y += 32.0;
            let list = self.x.plugins.clone();
            let more = (list.len() as f64 * 54.0 + 150.0 - most).max(0.0);
            self.x.pop_scroll = self.x.pop_scroll.min(more);
            let top = y;
            if on { self.g.push(r(a.x, top, a.w, most - 150.0 + 32.0)); y -= self.x.pop_scroll; }
            for p in &list {
                let row = r(a.x + 4.0, y, a.w - 8.0, 52.0);
                let (off, id) = (p.b("blocked"), p.s("id"));
                if on {
                    if self.hot(row) { self.g.round(row, 6.0, bg3()); }
                    self.hit(row, Act::Do("plugin-use", id.clone()), Cursor::Hand, "");
                    self.plugin_icon(p, r(row.x + 10.0, y + 15.0, 22.0, 22.0));
                    let k = if off { 0.45 } else { 1.0 };
                    let tw = w - 92.0;
                    let n = self.g.textc(&title(p), row.x + 42.0, y + 17.0, st(14.1, 600).max(tw), fade(strong(), k));
                    if off { self.g.textc("BLOCKED", row.x + 48.0 + n, y + 17.0, st(10.5, 600), RED); } else if !p.b("connected") { self.g.textc("not running", row.x + 48.0 + n, y + 17.0, st(11.5, 400), muted()); }
                    let d = if p.get("commands").arr().is_empty() { p.s("description") } else { format!("/{id}  {}", p.s("description")) };
                    self.g.textc(&d, row.x + 42.0, y + 35.0, st(12.2, 400).max(tw), fade(muted(), k));
                    let mut bx = row.right() - 34.0;
                    self.tool("block", r(bx, y + 13.0, 26.0, 26.0), 18.0, if off { RED } else { muted() }, Act::Do("plugin-block", id.clone()), if off { "Unblock" } else { "Block for me: hide it, and send it nothing" });
                    if !p.get("panel").is_null() && !off { bx -= 28.0; let pin = self.pinned(p); self.tool("keep", r(bx, y + 13.0, 26.0, 26.0), 18.0, if pin { accent() } else { muted() }, Act::Do("plugin-pin", id), if pin { "Unpin from the bar" } else { "Pin to the bar" }); }
                }
                y += 54.0;
            }
            if on { self.g.pop(); y += self.x.pop_scroll; }
            y = y.min(top + most - 150.0 + 32.0);
            if on { self.g.rect(r(a.x, y + 2.0, a.w, 1.0), line()); }
            y += 11.0;
            small(self, "Plugins run on the server: whoever runs it can see what you send them, and any channel the signed member list lets them read. They can play into calls but never hear them. Type / in a channel for their commands.", &mut y, muted(), on);
            return y + 11.0 - a.y;
        }
        let p = self.plugin(id);
        let name = title(&p);
        if on {
            self.plugin_icon(&p, r(x, y, 22.0, 22.0));
            let n = self.g.textc(&name, x + 30.0, y + 11.0, st(14.4, 700).max(w - 150.0), strong());
            self.badge("PLUGIN", x + 38.0 + n, y + 11.0);
            let pin = self.pinned(&p);
            self.tool("keep", r(a.right() - 66.0, y - 2.0, 26.0, 26.0), 18.0, if pin { accent() } else { muted() }, Act::Do("plugin-pin", id.into()), if pin { "Unpin from the bar" } else { "Pin to the bar" });
            self.tool("close", r(a.right() - 38.0, y - 2.0, 26.0, 26.0), 18.0, muted(), Act::CloseDialog, "Close");
        }
        y += 34.0;
        let panel = self.panel_of(&p);
        if !p.b("connected") { small(self, &format!("{name} isn’t running right now."), &mut y, muted(), on); }
        else if let Some((board, j, at)) = panel { for b in j.get("blocks").arr().iter().take(40) { y = self.block(id, &board, b, at, x, y, w, a.y + most - 60.0, on) + 10.0; } y -= 10.0; }
        else { small(self, "Nothing to show yet.", &mut y, muted(), on); }
        if let Some(s) = self.x.said.take() {
            if s.panel && s.plugin == id { y += 12.0; y += self.paint_said(&s, &name, x, y, w, on); }
            self.x.said = Some(s);
        }
        y += 12.0;
        if !p.get("commands").arr().is_empty() {
            if on {
                self.g.rect(r(a.x, y, a.w, 1.0), line());
                let t = format!("Or type /{id} in a channel for its commands.");
                let l = self.g.layout(&t, st(12.0, 400).max(w), &[(8..9 + id.len(), Mark::Color(accent()))]);
                self.g.draw(&l, x, y + 9.0, muted());
                self.hit(r(x, y + 4.0, l.w, 24.0), Act::Do("plugin-type", id.into()), Cursor::Hand, "");
            }
            y += 33.0;
        }
        y - a.y
    }

    /// One piece of a panel; gives where it ends.
    fn block(&mut self, id: &str, board: &str, b: &Json, at: Instant, x: f64, mut y: f64, w: f64, low: f64, on: bool) -> f64 {
        let click = |act: &str, v: &str| Act::Do("plugin-click", [id, board, act, v].join("\0"));
        match b.get("type").str() {
            "title" => {
                let l = self.g.layout(&b.s("text"), st(15.7, 700).wrap(w, 20.4), &[]);
                let link = b.s("link");
                if on { self.g.draw(&l, x, y, strong()); if link.starts_with("http") { self.hit(r(x, y, l.w, l.h), Act::Link(link), Cursor::Hand, ""); } }
                y += l.h;
                if !b.s("sub").is_empty() { let l = self.g.layout(&b.s("sub"), st(12.8, 400).wrap(w, 17.0), &[]); if on { self.g.draw(&l, x, y + 2.0, muted()); } y += l.h + 2.0; }
                y
            }
            "progress" => {
                let (dur, live) = (b.i("duration_ms").max(0), b.b("live"));
                let mut t = b.i("elapsed_ms").max(0);
                if b.b("running") { t += at.elapsed().as_millis() as i64; if on { self.tick_in(1000); } }
                if dur > 0 { t = t.min(dur); }
                if on {
                    self.g.round(r(x, y, w, 4.0), 2.0, bg3());
                    let k = if live || dur == 0 { 1.0 } else { t as f64 / dur as f64 };
                    if k > 0.0 { self.g.round(r(x, y, (w * k).max(4.0), 4.0), 2.0, if live { RED } else { accent() }); }
                    self.g.text(&if live { format!("LIVE · {}", clock(t)) } else { clock(t) }, x, y + 8.0, st(11.5, 400), muted());
                    if !live && dur > 0 { let l = self.g.layout(&clock(dur), st(11.5, 400), &[]); self.g.draw(&l, x + w - l.w, y + 8.0, muted()); }
                }
                y + 22.0
            }
            "buttons" => {
                let v: Vec<(Json, f64, f64, bool)> = b.get("buttons").arr().iter().take(8).map(|c| {
                    let ic = self.g.has_icon(c.get("icon").str());
                    let h = if c.get("style").str() == "primary" { 44.0 } else { 36.0 };
                    let lw = if ic { h } else { self.g.layout(&c.s("label"), st(12.8, 600), &[]).w + 28.0 };
                    (c.clone(), lw, h, ic)
                }).collect();
                let all = v.iter().map(|c| c.1).sum::<f64>() + 10.0 * v.len().saturating_sub(1) as f64;
                let high = v.iter().map(|c| c.2).fold(0.0, f64::max);
                let mut bx = x + ((w - all) / 2.0).max(0.0);
                for (c, bw, h, ic) in v {
                    if on {
                        let q = r(bx, y + (high - h) / 2.0, bw, h);
                        let (style, off) = (c.s("style"), c.b("disabled"));
                        let hot = self.hot(q) && !off;
                        let (bg, fg) = match style.as_str() { "primary" => (accent(), WHITE), "on" => (fade(accent(), 0.18), accent()), "danger" if hot => (RED, WHITE), _ => (bg3(), ink()) };
                        let k = if off { 0.4 } else { 1.0 };
                        self.g.round(q, h / 2.0, fade(if hot { lighten(bg) } else { bg }, k * if style == "on" { 0.18 } else { 1.0 }));
                        if style == "on" { self.g.border(q, h / 2.0, 1.0, fade(accent(), 0.55)); }
                        if ic { let z = if style == "primary" { 24.0 } else { 20.0 }; self.g.icon(c.get("icon").str(), q.mid().0 - z / 2.0, q.mid().1 - z / 2.0, z, fade(fg, k)); } else { self.g.centre(&c.s("label"), q, st(12.8, 600), fade(fg, k)); }
                        if !off { self.hit(q, click(c.get("action").str(), &c.get("value").s_()), Cursor::Hand, ""); }
                    }
                    bx += bw + 10.0;
                }
                y + high
            }
            "input" => {
                if on {
                    let go = if b.s("button").is_empty() { "Send".into() } else { b.s("button") };
                    let bw = self.g.layout(&go, st(13.1, 600), &[]).w + 28.0;
                    self.need(BOX, false, false);
                    self.x.plugin_box = [id, board, b.get("action").str()].join("\0");
                    self.input_box(BOX, r(x, y, w - bw - 6.0, 34.0), &b.s("placeholder"));
                    self.button(&go, r(x + w - bw, y, bw, 34.0), 13.1, accent(), WHITE, Act::Do("plugin-typed", String::new()));
                }
                y + 34.0
            }
            "list" => {
                if !b.s("title").is_empty() { if on { self.g.text(&b.s("title").to_uppercase(), x, y, st(11.2, 800).spacing(0.34).max(w), muted()); } y += 20.0; }
                let items = b.get("items").arr();
                if items.is_empty() { let t = if b.s("empty").is_empty() { "Nothing here.".into() } else { b.s("empty") }; if on { self.g.text(&t, x + 6.0, y, st(12.8, 400).max(w), muted()); } return y + 20.0; }
                // As many as there's room for, and the rest by scrolling.
                let room = ((low - y) / 40.0).floor().max(2.0).min(items.len() as f64);
                let first = ((self.x.pop_scroll / 40.0) as usize).min(items.len() - room as usize);
                self.x.pop_scroll = self.x.pop_scroll.min((items.len() as f64 - room) * 40.0);
                for (i, t) in items.iter().enumerate().skip(first).take(room as usize) {
                    if on {
                        let row = r(x - 6.0, y, w + 12.0, 38.0);
                        let hot = self.hot(row);
                        if hot { self.g.round(row, 6.0, bg3()); }
                        let l = self.g.layout(&(i + 1).to_string(), st(12.0, 400), &[]);
                        self.g.draw(&l, row.x + 24.0 - l.w, row.mid().1 - l.h / 2.0, muted());
                        let acts = t.get("actions").arr();
                        let tw = w - 24.0 - 26.0 * acts.len().min(4) as f64;
                        let cy = if t.s("sub").is_empty() { row.mid().1 } else { self.g.textc(&t.s("sub"), row.x + 32.0, y + 27.0, st(11.8, 400).max(tw), muted()); y + 12.0 };
                        self.g.textc(&t.s("title"), row.x + 32.0, cy, st(13.4, 400).max(tw), strong());
                        if hot { for (k, c) in acts.iter().take(4).rev().enumerate() { let q = r(row.right() - 28.0 - 26.0 * k as f64, y + 7.0, 24.0, 24.0); let ic = c.s("icon"); self.tool(if let Some(n) = super::icons::ICONS.iter().find(|i| i.0 == ic) { n.0 } else { "close" }, q, 16.0, muted(), click(c.get("action").str(), &c.get("value").s_()), ""); } }
                    }
                    y += 40.0;
                }
                let more = if items.len() as f64 > room { format!("{} of {} — scroll for the rest", room, items.len()) } else { b.s("more") };
                if !more.is_empty() { if on { self.g.text(&more, x + 6.0, y, st(12.0, 400).max(w), muted()); } y += 18.0; }
                y
            }
            "text" => { let l = self.g.layout(&b.s("text"), st(14.1, 400).wrap(w, 20.4), &[]); if on { self.g.draw(&l, x, y, if b.get("style").str() == "muted" { muted() } else { ink() }); } y + l.h }
            _ => y - 10.0,
        }
    }

    /// The box with what a plugin said; gives its height.
    pub fn paint_said(&mut self, s: &Said, name: &str, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let l = self.g.layout(&s.text, st(13.6, 400).wrap(w - 26.0, 19.7), &[]);
        let h = l.h.min(240.0) + 40.0;
        if on {
            let b = r(x, y, w, h);
            let c = if s.error { RED } else { accent() };
            self.g.round(b, 6.0, bg1());
            self.g.border(b, 6.0, 1.0, line());
            self.g.corners(r(x, y, 3.0, h), [3.0, 0.0, 0.0, 3.0], c);
            self.hit(b, Act::None, Cursor::Arrow, "");
            if !s.pending { self.g.icon(if s.error { "error" } else { "smart_toy" }, x + 12.0, y + 9.0, 15.0, c); }
            let nx = x + if s.pending { 12.0 } else { 33.0 };
            let n = self.g.textc(name, nx, y + 17.0, st(12.5, 700), strong());
            self.g.textc(if s.pending { "Sent" } else { "Only you can see this" }, nx + n + 7.0, y + 17.0, st(11.5, 400), muted());
            self.tool("close", r(b.right() - 26.0, y + 6.0, 20.0, 20.0), 15.0, muted(), Act::Do("plugin-hush", String::new()), "Dismiss");
            self.g.push(r(x, y + 28.0, w, h - 34.0));
            self.g.draw(&l, x + 12.0, y + 30.0, ink());
            self.g.pop();
        }
        h
    }
    pub fn badge(&mut self, t: &str, x: f64, cy: f64) -> f64 { let k = self.g.layout(t, st(10.0, 700), &[]); self.g.round(r(x, cy - 7.0, k.w + 8.0, 14.0), 3.0, accent_dim()); self.g.draw(&k, x + 4.0, cy - k.h / 2.0, strong()); k.w + 8.0 }

    pub fn plugin_said(&mut self, plugin: String, board: String, text: String, error: bool) {
        if self.plugin(&plugin).b("blocked") { return; }
        let panel = self.x.asked.as_ref().is_some_and(|a| a.0 == plugin && a.1 && a.2.elapsed().as_secs() < 120) && matches!(&self.dialog, Some(Dialog::Plugin(p)) if *p == plugin);
        if !panel && !board.is_empty() && board != self.board { let n = title(&self.plugin(&plugin)); return self.toast(format!("{n}: {text}")); }
        self.x.said = Some(Said { plugin, text, error, pending: false, panel, at: Instant::now() });
    }

    pub fn plugin_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "plugin-use" => {
                let p = self.plugin(arg);
                if p.b("blocked") { let n = title(&p); self.toast(format!("You’ve blocked {n} — unblock it first")); }
                else if p.get("panel").is_null() { self.plugin_do("plugin-type", arg); } else { self.x.pop_scroll = 0.0; self.dialog = Some(Dialog::Plugin(arg.into())); }
            }
            "plugin-type" => { self.dialog = None; self.field(Box_::Compose).set(&format!("/{arg} ")); self.focus(Some(Box_::Compose)); self.typed_in(Box_::Compose); }
            "plugin-pin" => { let on = !self.pinned(&self.plugin(arg)); let k = self.pins_key(); self.prefs.at("plugin_pins").at(&k).set(arg, on); self.save_prefs(); }
            "plugin-block" => { let on = !self.plugin(arg).b("blocked"); self.send(Cmd::Block(arg.into(), on)); let n = title(&self.plugin(arg)); self.chans.values_mut().for_each(|c| c.heights.clear()); self.toast(if on { format!("Blocked {n} for you.") } else { format!("Unblocked {n}.") }); }
            "plugin-hush" => self.x.said = None,
            "plugin-click" => { let v: Vec<&str> = arg.split('\0').collect(); if v.len() == 4 && !v[2].is_empty() { self.x.asked = Some((v[0].into(), true, Instant::now())); self.send(Cmd::Click { plugin: v[0].into(), board: v[1].into(), action: v[2].into(), value: v[3].into() }); } }
            "plugin-typed" => { let t = self.field(BOX).text.trim().to_string(); if !t.is_empty() { self.field(BOX).take(); let a = format!("{}\0{t}", self.x.plugin_box); self.plugin_do("plugin-click", &a); } }
            _ => return false,
        }
        true
    }
}
