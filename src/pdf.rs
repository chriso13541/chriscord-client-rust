//! PDFs, drawn as pictures and nothing else: no links, forms or scripts in
//! one do anything.
//!
//! The drawing's done by another copy of this program (`--draw-pdf`), given
//! the file on its standard input and asked for pages one at a time. A file
//! made to break it, or that takes for ever, ends that and not the app.

use crate::util::Res;
use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// Bigger than this, and it's one to download.
pub const MOST: u64 = 100 << 20;
/// The most pixels drawn at once (a page that needs more is drawn in parts).
pub const PIXELS: f64 = 12e6;
const PAGES: usize = 20_000;

/// A page, or part of one: how many pixels to a point, and which of them.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Ask { pub page: usize, pub scale: f64, pub x: u32, pub y: u32, pub w: u32, pub h: u32 }
#[derive(Debug)]
pub enum Said {
    /// It's open: each page's width and height in points.
    Open(Vec<(f64, f64)>),
    /// What was asked for, as the window's own pixels.
    Page(Ask, Vec<u32>),
    Bad(&'static str),
}

/// An open PDF. Let go of, it's closed.
pub struct Pdf { ask: Sender<Ask> }
impl Pdf {
    pub fn open(data: Arc<Vec<u8>>, say: impl Fn(Said) + Send + 'static) -> Pdf {
        let (ask, asked) = channel::<Ask>();
        let _ = std::thread::Builder::new().name("pdf".into()).spawn(move || {
            let mut h = match Helper::start(&data) { Ok(x) => { say(Said::Open(x.1)); x.0 } Err(e) => return say(Said::Bad(e)) };
            for a in asked {
                match h.draw(a) {
                    Ok(px) => say(Said::Page(a, px)),
                    // It ended over that page: another, for the rest.
                    Err(_) => { say(Said::Page(a, vec![])); match Helper::start(&data) { Ok(x) => h = x.0, Err(e) => return say(Said::Bad(e)) } }
                }
            }
        });
        Pdf { ask }
    }
    pub fn draw(&self, a: Ask) { let _ = self.ask.send(a); }
}

pub const DAMAGED: &str = "This PDF couldn’t be read — it may be damaged. Download it to try another app.";
pub const LOCKED: &str = "Password-protected — download it to open.";
pub const OTHER: &str = "Couldn’t show this PDF — download it to open.";

struct Helper { child: Child, to: ChildStdin, from: BufReader<ChildStdout> }
impl Drop for Helper { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
impl Helper {
    fn start(data: &[u8]) -> Result<(Helper, Vec<(f64, f64)>), &'static str> {
        // (On Linux by this name it's the same program even once a newer one's been put in its place.)
        let exe = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().map_err(|_| OTHER)? };
        let mut c = Command::new(exe);
        c.arg("--draw-pdf").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); } // no console
        let mut child = c.spawn().map_err(|_| OTHER)?;
        let (to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut h = Helper { child, to, from: BufReader::new(from) };
        let _ = h.to.write_all(&(data.len() as u32).to_le_bytes()).and_then(|_| h.to.write_all(data)).and_then(|_| h.to.flush());
        let n = h.num().map_err(|_| DAMAGED)?;
        match n { 0 => return Err(DAMAGED), u32::MAX => return Err(LOCKED), _ => {} }
        if n as usize > PAGES { return Err(OTHER); }
        let mut v = vec![];
        for _ in 0..n { let (w, t) = (h.num().map_err(|_| DAMAGED)?, h.num().map_err(|_| DAMAGED)?); v.push((f32::from_bits(w) as f64, f32::from_bits(t) as f64)); }
        Ok((h, v))
    }
    fn num(&mut self) -> Res<u32> { let mut b = [0; 4]; self.from.read_exact(&mut b).map_err(|e| e.to_string())?; Ok(u32::from_le_bytes(b)) }
    fn draw(&mut self, a: Ask) -> Res<Vec<u32>> {
        let mut m = vec![];
        for n in [a.page as u32, (a.scale as f32).to_bits(), a.x, a.y, a.w, a.h] { m.extend(n.to_le_bytes()); }
        self.to.write_all(&m).and_then(|_| self.to.flush()).map_err(|e| e.to_string())?;
        let mut b = vec![0u8; a.w as usize * a.h as usize * 4];
        if self.num()? != b.len() as u32 { return Err("not what was asked for".into()); }
        self.from.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(b.chunks_exact(4).map(|p| 0xff00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect())
    }
}

/// The computer's own fonts for a PDF that only names its Chinese, Japanese or
/// Korean one: by script, plain ones and then ones with serifs.
const HAN: [(&str, [&[&str]; 2]); 4] = [
    ("Japan", [&["Noto Sans CJK JP", "Noto Sans JP", "Source Han Sans", "Yu Gothic", "Meiryo", "MS PGothic", "MS Gothic", "Hiragino Sans", "Hiragino Kaku Gothic ProN", "IPAPGothic", "IPAGothic", "TakaoPGothic", "TakaoGothic", "VL Gothic"], &["Noto Serif CJK JP", "Noto Serif JP", "Source Han Serif", "Yu Mincho", "MS PMincho", "MS Mincho", "Hiragino Mincho ProN", "IPAPMincho", "IPAMincho"]]),
    ("GB", [&["Noto Sans CJK SC", "Noto Sans SC", "Source Han Sans SC", "Source Han Sans CN", "Microsoft YaHei", "PingFang SC", "Hiragino Sans GB", "Heiti SC", "SimHei", "DengXian", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback"], &["Noto Serif CJK SC", "Noto Serif SC", "Source Han Serif SC", "SimSun", "NSimSun", "Songti SC", "STSong", "AR PL UMing CN"]]),
    ("CNS", [&["Noto Sans CJK TC", "Noto Sans TC", "Source Han Sans TC", "Microsoft JhengHei", "PingFang TC", "Heiti TC", "WenQuanYi Micro Hei", "Droid Sans Fallback"], &["Noto Serif CJK TC", "Noto Serif TC", "Source Han Serif TC", "PMingLiU", "MingLiU", "PMingLiU-ExtB", "MingLiU-ExtB", "Songti TC", "AR PL UMing TW"]]),
    ("Korea", [&["Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans K", "Malgun Gothic", "Apple SD Gothic Neo", "Gulim", "Dotum", "NanumGothic", "UnDotum", "Baekmuk Gulim"], &["Noto Serif CJK KR", "Noto Serif KR", "Source Han Serif K", "Batang", "AppleMyungjo", "NanumMyeongjo", "UnBatang", "Baekmuk Batang"]]),
];
/// Any font here with that script's characters, if none goes by a name that's
/// known: an upright one, as near that weight as there is.
fn has_it<'a>(db: &'a cosmic_text::fontdb::Database, script: &str, wish: cosmic_text::fontdb::Weight) -> Option<&'a cosmic_text::fontdb::FaceInfo> {
    let need = match script { s if s.starts_with("Japan") => "のア日語", s if s.starts_with("GB") => "国语这", s if s.starts_with("CNS") => "國語這", _ => "한글" };
    let mut all: Vec<_> = db.faces().collect();
    all.sort_by_key(|x| (x.style != cosmic_text::fontdb::Style::Normal, x.monospaced, x.weight.0.abs_diff(wish.0)));
    all.into_iter().find(|x| db.with_face_data(x.id, |d, i| swash::FontRef::from_index(d, i as usize).is_some_and(|f| need.chars().all(|c| f.charmap().map(c) != 0))).unwrap_or(false))
}
type Font = (hayro::hayro_interpret::font::FontData, u32);
/// A font for one that isn't in the file. The usual fourteen, or something
/// like it, come with the app; Chinese, Japanese and Korean ones are the
/// computer's, if it has any.
fn stand_in(q: &hayro::hayro_interpret::font::FontQuery) -> Option<Font> {
    use cosmic_text::fontdb::{Database, Source, Weight};
    use hayro::hayro_interpret::font::FontQuery;
    let f = match q { FontQuery::Standard(s) => return Some(s.get_font_data()), FontQuery::Fallback(f) => f };
    let or = || Some(f.pick_standard_font().get_font_data());
    let Some(c) = &f.character_collection else { return or() };
    let of = format!("{:?}", c.family);
    let Some((_, [plain, serif])) = HAN.iter().find(|h| of.starts_with(&format!("Adobe{}", h.0))) else { return or() };
    // (Looked for once, and only by a PDF that needs it.)
    static ALL: std::sync::OnceLock<Database> = std::sync::OnceLock::new();
    let db = ALL.get_or_init(|| { let mut d = Database::new(); d.load_system_fonts(); d });
    let name = f.post_script_name.as_deref().or(f.font_name.as_deref()).unwrap_or("").to_lowercase();
    let says = |v: &[&str]| v.iter().any(|w| name.contains(w));
    let book = !says(&["sans", "gothic", "kaku", "simhei", "gulim", "dotum"]) && (f.is_serif || says(&["ming", "song", "min-", "mincho", "myeongjo", "batang", "serif", "sun"]));
    let order = if book { [serif, plain] } else { [plain, serif] };
    let wish = if f.is_bold || f.font_weight >= 600 || name.contains("bold") { Weight::BOLD } else { Weight::NORMAL };
    let face = order.into_iter().copied().flatten().find_map(|n| db.faces().filter(|x| x.families.iter().any(|y| y.0.eq_ignore_ascii_case(n))).min_by_key(|x| x.weight.0.abs_diff(wish.0)));
    let Some(face) = face.or_else(|| has_it(db, of.trim_start_matches("Adobe"), wish)) else { return or() };
    let data = match &face.source { Source::File(p) | Source::SharedFile(p, _) => std::fs::read(p).ok()?, Source::Binary(b) => (**b).as_ref().to_vec() };
    Some((Arc::new(data), face.index))
}

/// The other program's side. Whatever goes wrong here, it just ends.
pub fn helper() {
    use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
    use hayro::kurbo::Affine;
    use hayro::vello_cpu::{color::palette::css::WHITE, Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
    use hayro::hayro_interpret::util::TransformExt;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    std::panic::set_hook(Box::new(|_| std::process::exit(3)));
    limit();
    // Busy since when, in tenths of a second (0: it's waiting to be asked).
    static BUSY: AtomicU64 = AtomicU64::new(1);
    let began = std::time::Instant::now();
    let now = move || began.elapsed().as_millis() as u64 / 100 + 1;
    std::thread::spawn(move || loop { std::thread::sleep(std::time::Duration::from_millis(500)); let b = BUSY.load(SeqCst); if b > 0 && now() > b + 250 { std::process::exit(4); } });
    // (A page can be nested deeper than the usual room for it.)
    let _ = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        let mut o = std::io::stdout().lock();
        let num = || { let mut b = [0; 4]; std::io::stdin().lock().read_exact(&mut b).ok().map(|_| u32::from_le_bytes(b)) };
        let Some(n) = num().filter(|n| *n as u64 <= MOST) else { return };
        let mut d = vec![0; n as usize];
        if std::io::stdin().lock().read_exact(&mut d).is_err() { return; }
        let mut say = |b: &[u8]| o.write_all(b).and_then(|_| o.flush()).is_ok();
        let pdf = match Pdf::new(d) {
            Ok(p) => p,
            Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => { say(&u32::MAX.to_le_bytes()); return; }
            Err(_) => { say(&0u32.to_le_bytes()); return; }
        };
        let pages = pdf.pages();
        let mut b = (pages.len() as u32).to_le_bytes().to_vec();
        for p in pages.iter() { let (w, h) = p.render_dimensions(); b.extend(w.to_le_bytes()); b.extend(h.to_le_bytes()); }
        if !say(&b) { return; }
        let (cache, look, how) = (hayro::RenderCache::new(), hayro::hayro_interpret::InterpreterSettings { font_resolver: Arc::new(stand_in), ..Default::default() }, hayro::RenderSettings::default());
        let (mut ctx, mut px, mut res) = (RenderContext::new(1, 1), Pixmap::new(1, 1), Resources::default());
        loop {
            BUSY.store(0, SeqCst);
            let Some(a) = (0..6).map(|_| num()).collect::<Option<Vec<u32>>>() else { return };
            BUSY.store(now(), SeqCst);
            let (Some(page), s, w, h) = (pages.get(a[0] as usize), f32::from_bits(a[1]) as f64, a[4], a[5]) else { return };
            if w == 0 || h == 0 || w > 16_000 || h > 16_000 || w as f64 * h as f64 > PIXELS * 1.5 { return; }
            ctx.reset_and_resize(w as u16, h as u16);
            px.resize(w as u16, h as u16);
            let t = Affine::translate((-(a[2] as f64), -(a[3] as f64))) * Affine::scale(s) * page.initial_transform(true).to_kurbo();
            hayro::render_into(page, &cache, &look, &how, &mut ctx, t);
            ctx.flush();
            ctx.render_with(&mut px, &mut res, RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
            let d = px.data_as_u8_slice();
            if !say(&(d.len() as u32).to_le_bytes()) || !say(d) { return; }
        }
    }).map(|t| t.join());
}

/// A file that asks for all the memory there is gets no more than this.
fn limit() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" { fn setrlimit(what: i32, to: *const [u64; 2]) -> i32; }
        unsafe { setrlimit(9, &[3 << 30, 3 << 30]); } // RLIMIT_AS
    }
}
