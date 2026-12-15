//! "Playing …": finding the game that's open (games_linux.go and
//! games_match.go), by the same rules: Steam and Proton, Heroic and
//! Legendary, GOG, Minecraft, a few well-known programs, and your own list.

use crate::json::Json;
use crate::prefs;
use crate::session::{Cmd, Ev, EMIT};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const HELPERS: &[&str] = &["crashhandler", "crashreport", "crashpad", "crash_report", "crashsender", "setup", "redist", "dxsetup", "easyanticheat", "battleye", "beservice", "bsservice", "launcher", "updater", "webhelper", "reporter", "cefprocess", "overlay", "vrserver", "vrmonitor", "vrcompositor", "qtwebengine", "cefsharp", "installer", "patcher", "bootstrapper", "anticheat"];
const KNOWN: &[(&str, &str)] = &[("robloxplayerbeta.exe", "Roblox"), ("osu!.exe", "osu!"), ("minecraft.windows.exe", "Minecraft"), ("overwatch.exe", "Overwatch 2"), ("wow.exe", "World of Warcraft"), ("wowclassic.exe", "World of Warcraft Classic"), ("diablo iv.exe", "Diablo IV"), ("diablo iii64.exe", "Diablo III"), ("hearthstone.exe", "Hearthstone"), ("sc2_x64.exe", "StarCraft II"), ("valorant-win64-shipping.exe", "VALORANT"), ("league of legends.exe", "League of Legends"), ("cod.exe", "Call of Duty"), ("fortniteclient-win64-shipping.exe", "Fortnite"), ("r5apex.exe", "Apex Legends"), ("cs2.exe", "Counter-Strike 2"), ("dota2.exe", "Dota 2"), ("gta5.exe", "Grand Theft Auto V"), ("rocketleague.exe", "Rocket League"), ("eldenring.exe", "Elden Ring")];
const FOLDERS: &[&str] = &["/xboxgames/", "/ea games/", "/ubisoft game launcher/games/", "/riot games/", "/gog galaxy/games/", "/itch/apps/", "/epic games/", "/games/heroic/"];
const NOT_GAMES: &[&str] = &["steamworks", "steamvr", "steam controller configs", "steam linux runtime", "proton", "wallpaper engine", "riot client", "launcher", "directxredist", "vcredist"];
const MINECRAFT: &[&str] = &["net.minecraft.client.main.main", "net.minecraft.launchwrapper.launch", "net.fabricmc.loader", "org.quiltmc.loader", "cpw.mods.", "net.minecraftforge", "org.prismlauncher.entrypoint", "org.multimc.entrypoint", "org.polymc.entrypoint"];
const STEAM: &[&str] = &["steam", "steamwebhelper", "steam-runtime-launcher-service", "srt-bwrap", "pressure-vessel-wrap", "pressure-vessel-adverb", "reaper", "steam-launch-wrapper", "fossilize_replay", "gameoverlayui"];

fn not_game(n: &str) -> bool { let n = n.replace('_', " ").trim().to_lowercase(); n.is_empty() || NOT_GAMES.iter().any(|x| n.starts_with(x)) }
fn helper(exe: &str) -> bool { HELPERS.iter().any(|h| exe.contains(h)) || exe.ends_with("helper.exe") || (exe.starts_with("unins") && exe.ends_with(".exe")) }
fn base(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
/// A program's name without its folder or ending.
pub fn program_name(p: &str) -> String { let b = base(p); b.rsplit_once('.').map_or(b, |x| if x.0.is_empty() { b } else { x.0 }).into() }

#[derive(Default)]
struct Proc { pid: u32, paths: Vec<String>, args: Vec<String>, env: HashMap<String, String> }

/// (Only Linux says what's running this simply: nothing is found elsewhere yet.)
#[cfg(not(target_os = "linux"))]
fn procs() -> Vec<Proc> { vec![] }
#[cfg(target_os = "linux")]
fn procs() -> Vec<Proc> {
    use std::os::unix::fs::MetadataExt;
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
    let nul = |p: PathBuf| String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).split('\0').filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>();
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| {
        let pid: u32 = e.file_name().to_str()?.parse().ok()?;
        if pid == std::process::id() || e.metadata().ok()?.uid() != me { return None; }
        let d = e.path();
        let exe = std::fs::read_link(d.join("exe")).ok()?.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        let args = nul(d.join("cmdline"));
        let env: HashMap<String, String> = nul(d.join("environ")).iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
        let mut paths = vec![exe];
        paths.extend(wine_program(&args, &env));
        Some(Proc { pid, paths, args, env })
    }).collect()
}

/// The Windows program a Wine or Proton process runs, as a Linux path.
fn wine_program(args: &[String], env: &HashMap<String, String>) -> Option<String> {
    args.iter().filter(|a| a.to_lowercase().ends_with(".exe")).find_map(|a| {
        if a.starts_with('/') { return Some(a.clone()); }
        let mut c = a.chars();
        let (drive, colon, slash) = (c.next()?, c.next()?, c.next()?);
        if colon != ':' || !matches!(slash, '\\' | '/') { return None; }
        let rest = c.as_str().replace('\\', "/");
        match drive.to_ascii_uppercase() {
            'Z' => Some(format!("/{rest}")),
            'C' => env.get("WINEPREFIX").cloned().or_else(|| Some(format!("{}/pfx", env.get("STEAM_COMPAT_DATA_PATH")?))).map(|p| format!("{p}/drive_c/{rest}")),
            _ => None,
        }
    })
}

/// What's installed, read again every couple of minutes while it's needed.
#[derive(Default)]
struct Installed { read: Option<Instant>, steam: HashMap<String, String>, steam_dirs: HashMap<String, String>, heroic: Vec<(String, String)>, gog: HashMap<PathBuf, String> }

fn quoted(s: &str, key: &str) -> Vec<String> { s.lines().filter_map(|l| { let v: Vec<&str> = l.split('"').collect(); (v.len() >= 4 && v[1] == key).then(|| v[3].to_string()) }).collect() }
fn json(p: PathBuf) -> Json { std::fs::read_to_string(p).ok().and_then(|s| Json::parse(&s)).unwrap_or_default() }

impl Installed {
    fn fresh(&mut self) {
        if self.read.is_some_and(|t| t.elapsed() < Duration::from_secs(120)) { return; }
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        *self = Installed { read: Some(Instant::now()), ..Default::default() };
        let mut libs: Vec<PathBuf> = vec![];
        for root in [".local/share/Steam", ".steam/steam", ".steam/debian-installation", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam"] {
            let apps = home.join(root).join("steamapps");
            let more = std::fs::read_to_string(apps.join("libraryfolders.vdf")).unwrap_or_default();
            for l in std::iter::once(apps).chain(quoted(&more, "path").iter().map(|p| Path::new(p).join("steamapps"))) { if let Ok(l) = l.canonicalize() { if !libs.contains(&l) { libs.push(l); } } }
        }
        for l in &libs {
            for f in std::fs::read_dir(l).into_iter().flatten().flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                let Some(id) = n.strip_prefix("appmanifest_").and_then(|n| n.strip_suffix(".acf")) else { continue };
                let t = std::fs::read_to_string(f.path()).unwrap_or_default();
                let Some(name) = quoted(&t, "name").first().cloned() else { continue };
                if let Some(d) = quoted(&t, "installdir").first() { self.steam_dirs.insert(d.to_lowercase(), name.clone()); }
                self.steam.insert(id.into(), name);
            }
        }
        for c in [home.join(".config"), home.join(".var/app/com.heroicgameslauncher.hgl/config")] {
            for f in ["heroic/legendaryConfig/legendary/installed.json", "legendary/installed.json"] { for (_, g) in json(c.join(f)).fields() { if !g.s("title").is_empty() && !g.s("install_path").is_empty() { self.heroic.push((g.s("title"), g.s("install_path"))); } } }
            for g in json(c.join("heroic/gog_store/installed.json")).get("installed").arr() {
                let p = g.s("install_path");
                if p.is_empty() { continue; }
                let n = self.gog(&format!("{p}/x"));
                self.heroic.push((if n.is_empty() { base(&p).into() } else { n }, p));
            }
        }
    }
    /// A GOG game's name, from the file it leaves in its folder (or one of
    /// the three above the program's).
    fn gog(&mut self, path: &str) -> String {
        for d in Path::new(path).ancestors().skip(1).take(4).filter(|d| d.components().count() > 1) {
            let n = self.gog.entry(d.into()).or_insert_with(|| std::fs::read_dir(d).into_iter().flatten().flatten()
                .filter(|f| { let n = f.file_name(); let n = n.to_string_lossy(); n.starts_with("goggame-") && n.ends_with(".info") }).map(|f| json(f.path()).s("name")).find(|n| !n.is_empty()).unwrap_or_default());
            if !n.is_empty() { return n.clone(); }
        }
        String::new()
    }

    /// The game a program is, by where it is ("" if it isn't one).
    fn by_path(&mut self, path: &str) -> String {
        let lp = path.to_lowercase();
        let exe = base(&lp).to_string();
        if matches!(exe.as_str(), "javaw.exe" | "java.exe") || helper(&exe) { return String::new(); }
        if let Some(k) = KNOWN.iter().find(|k| k.0 == exe) { return k.1.into(); }
        let folder = |m: &str| { let i = lp.find(m)? + m.len(); let rest = path.get(i..)?; rest.find('/').filter(|j| *j > 0).map(|j| rest[..j].to_string()) };
        if lp.contains("/steamapps/common/") {
            let Some(d) = folder("/steamapps/common/") else { return String::new() };
            let n = self.steam_dirs.get(&d.to_lowercase()).cloned().unwrap_or(d.clone());
            return if not_game(&n) || not_game(&d) { String::new() } else { n };
        }
        let n = self.gog(path);
        if !n.is_empty() { return n; }
        FOLDERS.iter().find(|m| lp.contains(**m)).and_then(|m| folder(m)).filter(|d| !not_game(d)).unwrap_or_default()
    }

    fn identify(&mut self, p: &Proc, custom: &HashMap<String, String>) -> String {
        if let Some(g) = p.paths.iter().find_map(|x| custom.get(&x.to_lowercase())) { return g.clone(); }
        let exe = p.paths[0].to_lowercase();
        let b = base(&exe);
        if b.starts_with("java") { let c = p.args.join(" ").to_lowercase(); return if MINECRAFT.iter().any(|m| c.contains(m)) { "Minecraft".into() } else { String::new() }; }
        if b.starts_with("mcpelauncher-client") { return "Minecraft".into(); }
        if STEAM.contains(&b) || exe.contains("/steamapps/common/steamlinuxruntime") || exe.contains("/steamapps/common/proton") { return String::new(); }
        for k in ["SteamAppId", "SteamGameId", "STEAM_COMPAT_APP_ID"] { if let Some(n) = p.env.get(k).and_then(|id| self.steam.get(id)).filter(|n| !not_game(n)) { return n.clone(); } }
        for x in &p.paths {
            let lx = x.to_lowercase();
            if helper(base(&lx)) { continue; }
            if let Some((t, _)) = self.heroic.iter().find(|h| lx.starts_with(&format!("{}/", h.1.trim_end_matches('/').to_lowercase()))) { return if not_game(t) { String::new() } else { t.clone() }; }
            let g = self.by_path(x);
            if !g.is_empty() { return g; }
        }
        String::new()
    }
}

pub fn sharing() -> bool { prefs::window().get("share_game") != &Json::Bool(false) }
pub fn custom() -> Vec<Json> { prefs::window().get("custom_games").arr().to_vec() }
fn custom_names() -> HashMap<String, String> { custom().iter().map(|g| (g.s("path").to_lowercase(), if g.b("hidden") { String::new() } else { g.s("name") })).collect() }
pub fn change_custom(f: impl FnOnce(&mut Vec<Json>)) -> crate::util::Res<()> { prefs::change_window(|w| { let mut v = w.get("custom_games").arr().to_vec(); f(&mut v); if v.is_empty() { w.remove("custom_games") } else { w.set("custom_games", Json::Arr(v)); } }) }

/// What's open now that could be added: path, and the game it's found as.
pub fn open_programs() -> Vec<(String, String)> {
    const DULL: &[&str] = &["bash", "zsh", "fish", "sh", "dash", "tmux", "screen", "sudo", "su", "ssh", "ssh-agent", "gpg-agent", "wireplumber", "pulseaudio", "xwayland", "xorg", "plasmashell", "steamwebhelper", "reaper", "srt-bwrap", "wineserver", "winedevice.exe", "services.exe", "plugplay.exe", "explorer.exe", "rpcss.exe", "svchost.exe", "tabtip.exe", "conhost.exe"];
    const DULL_START: &[&str] = &["systemd", "dbus-", "pipewire", "kwin", "gnome-", "gsd-", "mutter", "xdg-", "at-spi", "ibus", "fcitx", "polkit", "kded", "kglobalaccel", "baloo", "tracker-", "evolution-", "gvfs", "goa-", "chriscord", "pressure-vessel"];
    let mut i = Installed::default();
    i.fresh();
    let mut out = BTreeMap::new();
    for p in procs() {
        if !["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|k| p.env.get(*k).is_some_and(|v| !v.is_empty())) { continue; }
        let path = p.paths.last().unwrap();
        let lp = path.to_lowercase();
        let b = base(&lp);
        if DULL.contains(&b) || DULL_START.iter().any(|s| b.starts_with(s)) || lp.starts_with("/usr/libexec/") || (lp.starts_with("/usr/lib/") && !lp.contains("/steam")) || (b.starts_with("wine") && p.paths.len() == 1) { continue; }
        out.entry((program_name(path).to_lowercase(), lp.clone())).or_insert_with(|| (path.clone(), i.by_path(path)));
    }
    out.into_values().collect()
}

fn alive(pid: u32) -> bool { std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !matches!(s.rsplit(") ").next().and_then(|r| r.chars().next()), Some('Z' | 'X'))) }

/// Watches for games on a thread of its own: every 15 seconds, and at once
/// when told something changed. Asleep for good while sharing is off.
pub fn watch(core: Sender<Cmd>) -> Sender<()> {
    let (tx, rx) = channel::<()>();
    let _ = std::thread::Builder::new().name("games".into()).spawn(move || {
        let mut now = (String::new(), 0u32);
        let mut i = Installed::default();
        std::thread::sleep(Duration::from_secs(5)); // let signing in finish first
        loop {
            let on = sharing();
            let mut found = (String::new(), 0);
            if on {
                i.fresh();
                let c = custom_names();
                let mut all: BTreeMap<String, u32> = BTreeMap::new();
                for p in procs() { let g = i.identify(&p, &c); if !g.is_empty() { all.entry(g).or_insert(p.pid); } }
                found = if let Some(pid) = all.get(&now.0) { (now.0.clone(), *pid) } else { all.into_iter().next().unwrap_or_default() };
                if found.0.is_empty() && !now.0.is_empty() && now.1 != 0 && alive(now.1) && !c.values().any(|n| n.is_empty()) { found = now.clone(); }
            }
            if found.0 != now.0 { let _ = core.send(Cmd::Game(found.0.clone())); if let Some(f) = EMIT.get() { f(Ev::Game(found.0.clone())); } }
            now = found;
            // While one's open, look for it closing more often (that's only a glance).
            let r = if !on { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else {
                let mut r = Err(RecvTimeoutError::Timeout);
                for _ in 0..5 { r = rx.recv_timeout(Duration::from_secs(3)); if r != Err(RecvTimeoutError::Timeout) || (now.1 != 0 && !alive(now.1)) { break; } }
                r
            };
            if r == Err(RecvTimeoutError::Disconnected) { return; }
        }
    });
    tx
}

#[cfg(test)]
#[test]
fn games() {
    let mut i = Installed { read: Some(Instant::now()), ..Default::default() };
    i.steam.insert("570".into(), "Dota 2".into());
    i.steam_dirs.insert("hades".into(), "Hades II".into());
    i.heroic.push(("Celeste".into(), "/home/x/Games/Heroic/Celeste/".into()));
    let no = HashMap::new();
    let mut f = |p: &str, env: &[(&str, &str)], args: &[&str]| { let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(); let args: Vec<String> = args.iter().map(|s| s.to_string()).collect(); let mut paths = vec![p.to_string()]; paths.extend(wine_program(&args, &env)); i.identify(&Proc { pid: 1, paths, args, env }, &no) };
    assert_eq!(f("/home/x/.local/share/Steam/steamapps/common/Hades/Hades", &[], &[]), "Hades II");
    assert_eq!(f("/x/steamapps/common/Other Game/bin/run", &[], &[]), "Other Game");
    assert_eq!(f("/x/steamapps/common/Proton 9/dist/wine", &[("SteamAppId", "570")], &[]), "");
    assert_eq!(f("/opt/wine64-preloader", &[("SteamAppId", "570")], &[]), "Dota 2");
    assert_eq!(f("/opt/wine64", &[("WINEPREFIX", "/p")], &["C:\\Games\\Wow.exe"]), "World of Warcraft");
    assert_eq!(f("/opt/wine64", &[], &["Z:\\home\\x\\Games\\Heroic\\Celeste\\Celeste.exe"]), "Celeste");
    assert_eq!(f("/usr/lib/jvm/java", &[], &["java", "net.minecraft.client.main.Main"]), "Minecraft");
    for dull in ["/usr/bin/firefox", "/x/steamapps/common/Hades/CrashHandler", "/usr/lib/jvm/java"] { assert_eq!(f(dull, &[], &[]), "", "{dull}"); }
}
