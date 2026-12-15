//! What's offered while you type in the message box: members after "@",
//! emoji after ":", and plugins' commands after "/" — those coloured in the
//! box as they're typed, with what each argument is for. Tab or Enter picks,
//! Esc closes.

use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Kind { #[default] None, User, Emoji, Plugin, Command, Args }
#[derive(Clone, Debug)]
struct Choice { /** What's put in, and in place of what. */ text: String, at: Range<usize>, /** What it's for: a name, an emoji's key, or where in the list. */ key: String }
#[derive(Default)]
pub struct Suggest { pub kind: Kind, list: Vec<Choice>, on: usize, title: String, pub error: String, /** Closed with Esc, until the text changes. */ shut: String }
impl Suggest { pub fn open(&self) -> bool { self.kind != Kind::None } }

/// The colours of a command as it's typed (the Go client's).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Paint_ { Slash, Plugin, Command, Arg, Number, Choice, Bad, Half }
pub fn paint_marks(v: &[(Range<usize>, Paint_)]) -> Marks {
    v.iter().flat_map(|(r, p)| {
        let c = match p { Paint_::Slash => muted(), Paint_::Plugin => accent(), Paint_::Command => rgb(0x6fd3a0), Paint_::Arg => strong(), Paint_::Number => rgb(0xf2b56b), Paint_::Choice => rgb(0xc7a2f5), Paint_::Bad => ink(), Paint_::Half => mix(accent(), muted(), 0.5) };
        let mut v = vec![(r.clone(), Mark::Color(c))];
        if *p == Paint_::Plugin { v.push((r.clone(), Mark::Back(fade(accent(), 0.18)))); }
        if *p == Paint_::Bad { v.push((r.clone(), Mark::Wrong)); v.push((r.clone(), Mark::Line(RED))); }
        v
    }).collect()
}

/// "/<plugin> <command> <arguments>", as far as it's been typed.
#[derive(Default, Debug)]
pub struct Typed { pub name: String, pub plugin: Json, /** The space after its name has been typed. */ pub named: bool, pub word: String, pub command: Json, /** Where the command's name ends, and whether there's a space after it. */ end: usize, spaced: bool, pub args: Vec<(String, String)>, pub marks: Vec<(Range<usize>, Paint_)>, pub missing: Vec<String>, pub bad: Vec<String>, /** The argument at the caret, and where it starts. */ arg: Option<usize>, from: usize }

/// Reads a command, or None for an ordinary message (parsePluginCommand).
pub fn command(v: &str, caret: usize, plugins: &[Json]) -> Option<Typed> {
    if !v.starts_with('/') || v.contains('\n') { return None; }
    let word = |t: &str| t.find(char::is_whitespace).unwrap_or(t.len());
    let space = |t: &str| t.len() - t.trim_start().len();
    let name_end = 1 + v[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(v.len() - 1);
    let name = v[1..name_end].to_lowercase();
    let gap = space(&v[name_end..]);
    let named = gap > 0;
    let plugin = plugins.iter().find(|p| !name.is_empty() && p.get("id").str() == name).cloned().unwrap_or_default();
    if (name.is_empty() && named) || (!name.is_empty() && plugin.is_null() && (named || !plugins.iter().any(|p| p.get("id").str().starts_with(&name)))) || (!named && name_end < v.len()) { return None; }
    let mut t = Typed { plugin, named, ..Default::default() };
    t.marks.push((0..1, Paint_::Slash));
    if name_end > 1 { t.marks.push((1..name_end, if t.plugin.is_null() { Paint_::Half } else { Paint_::Plugin })); }
    t.name = name;
    if t.plugin.is_null() || !named { return Some(t); }
    let at = name_end + gap;
    t.end = at + word(&v[at..]);
    t.word = v[at..t.end].to_string();
    let low = t.word.to_lowercase();
    let all = t.plugin.get("commands").arr().to_vec();
    t.command = all.iter().find(|c| c.get("name").str() == low).cloned().unwrap_or_default();
    if !t.word.is_empty() {
        let half = t.command.is_null() && caret == t.end && all.iter().any(|c| c.get("name").str().starts_with(&low));
        t.marks.push((at..t.end, if !t.command.is_null() { Paint_::Command } else if half { Paint_::Half } else { Paint_::Bad }));
        if t.command.is_null() && !half { t.bad.push(format!("{} has no command called {}", title(&t.plugin), t.word)); }
    }
    if t.command.is_null() { return Some(t); }
    t.spaced = v[t.end..].starts_with(char::is_whitespace);
    // The arguments in order: a word each, and the last text one the rest.
    let args = t.command.get("args").arr().to_vec();
    let mut i = t.end;
    for (k, a) in args.iter().enumerate() {
        let (kind, an) = (if a.s("type").is_empty() { "text".into() } else { a.s("type") }, a.s("name"));
        i += space(&v[i..]);
        if caret >= i || k == 0 { (t.arg, t.from) = (Some(k), i); }
        if i >= v.len() { if a.b("required") { t.missing.push(an); } continue; }
        let end = if k + 1 == args.len() && kind == "text" { v.trim_end().len() } else { i + word(&v[i..]) };
        let val = &v[i..end];
        let mut p = Paint_::Arg;
        if kind == "number" { p = Paint_::Number; if val.parse::<f64>().is_err() { p = Paint_::Bad; t.bad.push(format!("“{val}” isn’t a number ({an})")); } }
        else if kind == "choice" && !a.get("choices").arr().is_empty() {
            let c: Vec<&str> = a.get("choices").arr().iter().map(|c| c.str()).collect();
            p = if c.contains(&val) { Paint_::Choice } else if caret == end && c.iter().any(|c| c.starts_with(val)) { Paint_::Half } else { t.bad.push(format!("{an} is one of: {}", c.join(", "))); Paint_::Bad };
        }
        t.marks.push((i..end, p));
        t.args.push((an, val.into()));
        i = end;
    }
    i += space(&v[i..]);
    if i < v.len() { t.marks.push((i..v.len(), Paint_::Bad)); t.bad.push(format!("/{} {} doesn’t take that much", t.name, t.command.s("name"))); }
    Some(t)
}
pub fn title(p: &Json) -> String { [p.get("panel").s("title"), p.s("name"), p.s("id")].into_iter().find(|s| !s.is_empty()).unwrap_or_default() }

impl App {
    /// Plugins with commands that you haven't blocked.
    fn commanding(&self) -> Vec<Json> { self.x.plugins.iter().filter(|p| !p.get("commands").arr().is_empty() && !p.b("blocked")).cloned().collect() }
    pub fn typed_command(&self) -> Option<Typed> { let f = &self.boxes[&Box_::Compose]; if !f.text.starts_with('/') { return None; } command(&f.text, f.caret(), &self.commanding()) }

    /// Works out what to offer, after the box or its caret has changed.
    pub fn suggest(&mut self) {
        let f = &self.boxes[&Box_::Compose];
        let (t, caret) = (f.text.clone(), f.caret());
        let (was, on) = (self.x.sug.kind, self.x.sug.on);
        let mut s = Suggest { shut: std::mem::take(&mut self.x.sug.shut), ..Default::default() };
        if s.shut != t { s.shut.clear(); }
        let typed = command(&t, caret, &self.commanding());
        let at = if typed.is_none() && t.contains('@') { self.mentioned(&t) } else { vec![] };
        let f = self.field(Box_::Compose);
        f.paint = typed.as_ref().map(|c| paint_marks(&c.marks)).unwrap_or_else(|| at.into_iter().map(|r| (r, Mark::Back(fade(accent(), 0.3)))).collect());
        if typed.is_some() { f.wrong.clear(); }
        if !s.shut.is_empty() { self.x.sug = s; return; }
        if let Some(c) = typed { self.offer_commands(&mut s, &c, &t, caret); }
        else {
            let before = &t[..caret];
            // Back to the "@" or ":" that starts a word.
            let start = |c: char, most: usize| before.rfind(c).filter(|i| !before[*i + 1..].contains(char::is_whitespace) && before[*i + 1..].chars().count() <= most && before[..*i].chars().next_back().is_none_or(|b| b.is_whitespace() || b == '('));
            if let Some(i) = start('@', 32) {
                let q = before[i + 1..].to_lowercase();
                s.list = self.members_like(&q).into_iter().map(|u| Choice { text: format!("@{u} "), at: i..caret, key: u }).collect();
                (s.kind, s.title) = (Kind::User, if q.is_empty() { "Members".into() } else { format!("Members matching @{q}") });
            } else if let Some(i) = start(':', 32) {
                let q = before[i + 1..].to_lowercase();
                if q.len() >= 2 && q.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b)) {
                    s.list = self.emoji_like(&q).into_iter().map(|(name, key)| Choice { text: if key.starts_with("c:") { format!(":{name}: ") } else { format!("{key} ") }, at: i..caret, key: format!("{key}\0{name}") }).collect();
                    (s.kind, s.title) = (Kind::Emoji, format!("Emoji matching :{q}"));
                } else if q.len() > 2 && q.ends_with(':') {
                    // A whole :name: becomes its emoji (a server's own is sent as it is).
                    let name = q.trim_end_matches(':').to_string();
                    if !self.emoji.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) { if let Some(e) = super::emoji::named(&name) { self.field(Box_::Compose).replace(i..caret, e); } }
                }
            }
            if s.list.is_empty() { s.kind = Kind::None; }
        }
        if s.kind == was { s.on = on.min(s.list.len().saturating_sub(1)); }
        self.x.sug = s;
    }

    fn offer_commands(&mut self, s: &mut Suggest, c: &Typed, t: &str, caret: usize) {
        let all = self.commanding();
        if c.plugin.is_null() || !c.named {
            let end = 1 + c.name.len();
            s.list = all.iter().filter(|p| p.get("id").str().starts_with(&c.name)).map(|p| Choice { text: format!("/{} ", p.s("id")), at: 0..end, key: p.s("id") }).collect();
            (s.kind, s.title) = (Kind::Plugin, "Plugins".into());
            if s.list.is_empty() { s.kind = Kind::None; }
            return;
        }
        let args = !c.command.get("args").arr().is_empty();
        if c.command.is_null() || (caret <= c.end && !c.spaced && args) {
            let low = c.word.to_lowercase();
            s.list = c.plugin.get("commands").arr().iter().filter(|x| x.get("name").str().starts_with(&low)).map(|x| Choice { text: format!("/{} {}{}", c.name, x.s("name"), if x.get("args").arr().is_empty() { "" } else { " " }), at: 0..c.end + t[c.end..].len() - t[c.end..].trim_start().len(), key: x.s("name") }).collect();
            (s.kind, s.title) = (Kind::Command, format!("{} commands", title(&c.plugin)));
            return;
        }
        s.kind = Kind::Args;
        if let Some(a) = c.arg.and_then(|i| c.command.get("args").arr().get(i)) {
            let now = c.args.iter().find(|x| x.0 == a.s("name")).map(|x| x.1.clone()).unwrap_or_default();
            s.list = a.get("choices").arr().iter().map(|x| x.s_()).filter(|x| x.to_lowercase().starts_with(&now.to_lowercase()) && *x != now).map(|x| Choice { text: format!("{x} "), at: c.from..c.from + now.len(), key: x }).collect();
        }
    }

    fn members_like(&self, q: &str) -> Vec<String> {
        let mut v: Vec<(&Person, bool)> = self.people.list.iter().filter(|p| p.user != self.me).filter_map(|p| { let h = [p.user.to_lowercase(), p.nick.to_lowercase()]; h.iter().any(|h| h.contains(q)).then(|| (p, h.iter().any(|h| !h.is_empty() && h.starts_with(q)))) }).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.online.cmp(&a.0.online)).then(a.0.user.to_lowercase().cmp(&b.0.user.to_lowercase())));
        v.into_iter().take(8).map(|p| p.0.user.clone()).collect()
    }

    /// Puts the one that's lit into the box. False if there's none.
    pub fn accept(&mut self, i: Option<usize>) -> bool {
        let Some(c) = self.x.sug.list.get(i.unwrap_or(self.x.sug.on)).cloned() else { return false };
        if self.x.sug.kind == Kind::Emoji { let k = c.key.split('\0').next().unwrap_or("").to_string(); self.note_emoji(&k); }
        let kind = self.x.sug.kind;
        let f = self.field(Box_::Compose);
        let rest = f.text.get(c.at.end..).unwrap_or("").to_string();
        // Not two spaces where there's one already.
        let text = if c.text.ends_with(' ') && rest.starts_with(' ') && kind != Kind::Command { c.text.trim_end().to_string() } else { c.text };
        f.replace(c.at, &text);
        self.x.sug.kind = Kind::None;
        self.typed_in(Box_::Compose);
        self.dirty = true;
        true
    }
    /// A key while there's something offered. True if it was for that.
    pub fn suggest_key(&mut self, k: K, m: Mods) -> bool {
        if !self.x.sug.open() || self.focus != Some(Box_::Compose) { return false; }
        let n = self.x.sug.list.len();
        match k {
            K::Up | K::Down if n > 0 => self.x.sug.on = (self.x.sug.on + if k == K::Down { 1 } else { n - 1 }) % n,
            K::Tab if n > 0 => return self.accept(None),
            K::Enter if n > 0 && !m.shift => return self.accept(None),
            K::Esc => { let t = self.field(Box_::Compose).text.clone(); self.x.sug = Suggest { shut: t, ..Default::default() }; }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// Sends the box's command, if that's what it is. True if it was.
    pub fn send_command(&mut self) -> bool {
        let t = self.boxes[&Box_::Compose].text.trim().to_string();
        let Some(c) = command(&t, t.len(), &self.commanding()) else { return false };
        let name = title(&c.plugin);
        let wrong = if c.plugin.is_null() || !c.named { Some("Which plugin? Pick one above".into()) }
            else if c.command.is_null() { Some(if c.word.is_empty() { format!("Which {name} command? Pick one above") } else { format!("{name} has no command called {}", c.word) }) }
            else if let Some(b) = c.bad.first() { Some(b.clone()) }
            else if !c.missing.is_empty() { Some(format!("/{} {} needs {}", c.name, c.command.s("name"), c.missing.join(" and "))) }
            else if self.offline { Some("Not connected — try again in a moment".into()) } else { None };
        if let Some(w) = wrong { self.x.sug.shut.clear(); self.suggest(); if !self.x.sug.open() { self.x.sug.kind = Kind::Args; } self.x.sug.error = w; return true; }
        let mut args = Json::obj();
        for (k, v) in &c.args { args.set(k, v); }
        let (id, cmd, board) = (c.plugin.s("id"), c.command.s("name"), self.board.clone());
        self.send(Cmd::Command { plugin: id.clone(), command: cmd.clone(), args, board: board.clone() });
        // Everyone in the channel sees what was asked, as an ordinary
        // message: only the plugin's answers are just for you.
        self.send(Cmd::Send { tag: 0, board, text: self.tokens(&t), reply: String::new(), files: vec![] });
        self.field(Box_::Compose).take();
        self.x.sug = Suggest::default();
        self.x.asked = Some((id.clone(), false, Instant::now()));
        let said = c.args.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(" ");
        self.x.said = Some(plugins::Said { plugin: id.clone(), text: format!("/{id} {cmd} {said}").trim().into(), error: false, pending: true, panel: false, at: Instant::now() });
        true
    }

    /// Above the message box, `b`.
    pub fn paint_suggest(&mut self, b: Rect) {
        if !self.x.sug.open() || self.focus != Some(Box_::Compose) { return; }
        let s = std::mem::take(&mut self.x.sug);
        let typed = self.typed_command();
        let cmd = typed.is_some();
        let (rows, rh) = (s.list.len().min(9), if cmd { 32.0 } else { 34.0 });
        let first = s.on.saturating_sub(rows.saturating_sub(1));
        let sig = s.kind == Kind::Args;
        let none = s.kind == Kind::Command && s.list.is_empty();
        let err = if none { typed.as_ref().map(|c| format!("{} has no command starting “{}”", title(&c.plugin), c.word)).unwrap_or_default() } else { s.error.clone() };
        let h = 12.0 + if sig { 54.0 } else { 24.0 } + rows as f64 * rh + if err.is_empty() { 0.0 } else { 26.0 } + if cmd { 32.0 } else { 0.0 };
        let w = if cmd { b.w } else { 380f64.min(b.w) };
        let a = r(b.x, b.y - h - 6.0, w, h);
        self.shadow(a, 8.0);
        self.g.round(a, 8.0, bg1());
        self.g.border(a, 8.0, 1.0, line());
        self.hit(a, Act::None, Cursor::Arrow, "");
        let mut y = a.y + 6.0;
        if let (true, Some(c)) = (sig, &typed) {
            self.signature(c.plugin.get("id").str(), &c.command, c.arg, a.x + 14.0, y + 14.0, a.w - 28.0);
            let x = a.x + 14.0;
            match c.arg.and_then(|i| c.command.get("args").arr().get(i)) {
                Some(g) => {
                    let n = g.s("name");
                    let mut t = n.clone();
                    if !matches!(g.get("type").str(), "" | "text") { t += &format!(" · {}", g.s("type")); }
                    if !g.b("required") { t += " · optional"; }
                    if !g.s("description").is_empty() { t += &format!(" — {}", g.s("description")); }
                    let l = self.g.layout(&t, st(13.1, 400).max(a.w - 28.0), &[(0..n.len(), Mark::Bold), (0..n.len(), Mark::Color(ink()))]);
                    self.g.draw(&l, x, y + 30.0, muted());
                }
                None => { self.g.text(&c.command.s("description"), x, y + 30.0, st(13.1, 400).max(a.w - 28.0), muted()); }
            }
            y += 54.0;
        } else { self.g.textc(&s.title.to_uppercase(), a.x + 14.0, y + 11.0, st(10.9, 800).spacing(0.33).max(a.w - 28.0), muted()); y += 24.0; }
        for (i, c) in s.list.iter().enumerate().skip(first).take(rows) {
            let row = r(a.x + 6.0, y, a.w - 12.0, rh);
            if i == s.on || self.hot(row) { self.g.round(row, 4.0, bg3()); }
            let cy = row.mid().1;
            match s.kind {
                Kind::User => {
                    let p = self.people.list.iter().find(|p| p.user == c.key).cloned().unwrap_or_default();
                    self.avatar(&c.key, row.x + 8.0, cy - 11.0, 22.0, 10.4, 1.0);
                    let n = self.display(&c.key);
                    let w = self.g.textc(&n, row.x + 40.0, cy, st(14.1, 600).max(row.w * 0.5), strong());
                    if n != c.key { self.g.textc(&c.key, row.x + 48.0 + w, cy, st(12.5, 400).max(row.w * 0.3), muted()); }
                    if p.online { let l = self.g.layout(if p.idle { "away" } else { "online" }, st(12.0, 400), &[]); self.g.draw(&l, row.right() - l.w - 10.0, cy - l.h / 2.0, muted()); }
                }
                Kind::Emoji => {
                    let (k, n) = c.key.split_once('\0').unwrap_or((&c.key, ""));
                    self.emoji_key(k, r(row.x + 8.0, cy - 11.0, 22.0, 22.0));
                    self.g.textc(&format!(":{n}:"), row.x + 40.0, cy, st(14.1, 400).max(row.w - 50.0), strong());
                }
                Kind::Plugin => {
                    let p = self.x.plugins.iter().find(|p| p.get("id").str() == c.key).cloned().unwrap_or_default();
                    self.plugin_icon(&p, r(row.x + 8.0, cy - 9.0, 18.0, 18.0));
                    let l = self.g.layout(&format!("/{}", c.key), st(14.1, 400), &paint_marks(&[(0..1, Paint_::Slash), (1..1 + c.key.len(), Paint_::Plugin)]));
                    self.g.draw(&l, row.x + 36.0, cy - l.h / 2.0, ink());
                    let d = p.s("description");
                    self.g.textc(&if d.is_empty() { title(&p) } else { format!("{} — {d}", title(&p)) }, row.x + 48.0 + l.w, cy, st(12.8, 400).max(row.w - l.w - 60.0), muted());
                }
                Kind::Command => if let Some(t) = &typed {
                    let x = t.plugin.get("commands").arr().iter().find(|x| x.get("name").str() == c.key).cloned().unwrap_or_default();
                    let w = self.signature(&t.name, &x, None, row.x + 8.0, cy, row.w * 0.6);
                    self.g.textc(&x.s("description"), row.x + 20.0 + w, cy, st(12.8, 400).max(row.w - w - 30.0), muted());
                },
                _ => { self.g.textc(&c.key, row.x + 8.0, cy, st(14.1, 400).max(row.w - 16.0), rgb(0xc7a2f5)); }
            }
            self.hit(row, Act::Suggest(i), Cursor::Hand, "");
            y += rh;
        }
        if !err.is_empty() { self.g.textc(&err, a.x + 14.0, y + 12.0, st(13.4, 400).max(a.w - 28.0), rgb(0xf47373)); y += 26.0; }
        if let Some(c) = typed {
            self.g.rect(r(a.x + 1.0, y + 3.0, a.w - 2.0, 1.0), line());
            let p = if c.plugin.is_null() { s.list.get(s.on).and_then(|x| self.x.plugins.iter().find(|p| p.get("id").str() == x.key)).cloned().unwrap_or_default() } else { c.plugin };
            let n = if p.is_null() { "the plugin".into() } else { title(&p) };
            let keys = if s.kind == Kind::Args && s.list.is_empty() { format!("Enter sends it to {n}  ·  ") } else if s.list.is_empty() { String::new() } else { "Tab or Enter picks  ·  Esc closes  ·  ".into() };
            let w = self.g.textc(&keys, a.x + 14.0, y + 19.0, st(11.5, 400), muted());
            let sealed = p.b("sealed");
            self.g.icon(if sealed { "lock" } else { "lock_open" }, a.x + 14.0 + w, y + 12.0, 13.0, muted());
            self.g.textc(&if sealed { format!("End-to-end encrypted to {n}. The command is posted in the channel too") } else { "Goes to the plugin on this server, not end-to-end encrypted".into() }, a.x + 31.0 + w, y + 19.0, st(11.5, 400).max(a.w - w - 45.0), muted());
        }
        self.x.sug = s;
    }

    /// "/music play <song> [volume]", with the argument you're on lit.
    fn signature(&mut self, plugin: &str, c: &Json, on: Option<usize>, x: f64, cy: f64, w: f64) -> f64 {
        let mut t = format!("/{plugin} ");
        let mut m = vec![(0..1, Mark::Color(muted())), (1..1 + plugin.len(), Mark::Color(accent())), (1..1 + plugin.len(), Mark::Back(fade(accent(), 0.18)))];
        let a = t.len();
        t += c.get("name").str();
        m.push((a..t.len(), Mark::Color(rgb(0x6fd3a0))));
        for (i, g) in c.get("args").arr().iter().enumerate() {
            t.push(' ');
            let a = t.len();
            t += &if g.b("required") { format!("<{}>", g.s("name")) } else { format!("[{}]", g.s("name")) };
            m.push((a..t.len(), Mark::Color(if on == Some(i) { strong() } else { muted() })));
            if on == Some(i) { m.push((a..t.len(), Mark::Back(fade(accent(), 0.2)))); }
        }
        let l = self.g.layout(&t, st(14.1, 400).max(w), &m);
        self.g.draw(&l, x, cy - l.h / 2.0, ink());
        l.w
    }
}

#[cfg(test)]
#[test]
fn commands() {
    let p = [Json::parse(r#"{"id":"music","name":"Music","commands":[{"name":"play","args":[{"name":"song","required":true}]},{"name":"volume","args":[{"name":"level","type":"number","required":true}]},{"name":"loop","args":[{"name":"mode","type":"choice","choices":["off","track","queue"]}]},{"name":"skip"}]}"#).unwrap()];
    let c = |t: &str| command(t, t.len(), &p);
    assert!(c("/").is_some() && c("/mu").is_some() && c("/x").is_none() && c("/ a").is_none() && c("hi /music").is_none() && c("/music\nplay").is_none() && c("/usr/bin").is_none() && c("/music/x").is_none());
    let t = c("/music play never gonna  ").unwrap();
    assert_eq!((t.args, t.bad.len(), t.missing.len()), (vec![("song".into(), "never gonna".into())], 0, 0));
    assert_eq!(c("/music play").unwrap().missing, ["song"]);
    assert_eq!(c("/music volume loud").unwrap().bad, ["“loud” isn’t a number (level)"]);
    assert_eq!(c("/music volume 50 x").unwrap().bad, ["/music volume doesn’t take that much"]);
    assert_eq!(c("/music loop tr").unwrap().marks.last().unwrap().1, Paint_::Half);
    assert_eq!(c("/music loop cheese ").unwrap().bad.len(), 1);
    assert_eq!(c("/music sk").unwrap().marks.last().unwrap().1, Paint_::Half);
    assert_eq!(c("/music zz").unwrap().bad, ["Music has no command called zz"]);
    assert_eq!(c("/MUSIC Skip").unwrap().command.s("name"), "skip");
}
