//! The "choose files" window. It's the desktop's own (GTK's, which is also
//! what asks the desktop portal), run in a second, short-lived copy of this
//! program: `chriscord-rust --pick-files`. That way GTK is never loaded into the
//! client itself, and needn't be installed for the rest to work — zenity or
//! kdialog do instead. On Windows and macOS it's the system's own (rfd).

use std::path::PathBuf;

/// What's being chosen.
#[derive(Clone, Copy, PartialEq)]
pub enum What { Files, Picture, Program, Folder, Save }
/// Where to save a file, starting from `dir` and `name`.
pub fn save(dir: &std::path::Path, name: &str) -> Result<Option<PathBuf>, String> { ask(What::Save, &dir.to_string_lossy(), name).map(|v| v.into_iter().next()) }

#[cfg(any(windows, target_os = "macos"))]
pub fn child(_: &[String]) -> i32 { 1 }
#[cfg(any(windows, target_os = "macos"))]
pub fn ask(what: What, folder: &str, name: &str) -> Result<Vec<PathBuf>, String> {
    let d = rfd::AsyncFileDialog::new();
    let d = if folder.is_empty() { d } else { d.set_directory(folder) };
    let d = if name.is_empty() { d } else { d.set_file_name(name) };
    Ok(pollster::block_on(async {
        match what {
            What::Files => d.set_title("Attach files").pick_files().await.unwrap_or_default(),
            What::Picture => d.set_title("Choose a picture").add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp", "bmp"]).pick_file().await.into_iter().collect(),
            What::Program => d.set_title("Choose the game's program").pick_file().await.into_iter().collect(),
            What::Folder => d.set_title("Choose a folder").pick_folder().await.into_iter().collect(),
            What::Save => d.set_title("Save as").save_file().await.into_iter().collect(),
        }
    }).into_iter().map(|f| f.path().to_path_buf()).collect())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub use desktop::*;
#[cfg(not(any(windows, target_os = "macos")))]
mod desktop {
use super::What;
use std::ffi::{c_char, c_int, c_void, CStr, OsStr};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

type P = *mut c_void;
extern "C" {
    fn dlopen(f: *const c_char, flags: c_int) -> P;
    fn dlsym(h: P, n: *const c_char) -> P;
}
/// A function from a library opened while running.
pub unsafe fn sym(lib: &CStr, name: &CStr) -> Option<P> {
    let h = dlopen(lib.as_ptr(), 2);
    if h.is_null() { return None; }
    Some(dlsym(h, name.as_ptr())).filter(|p| !p.is_null())
}

const NO_GTK: i32 = 3;

const KINDS: [(What, &CStr, &CStr, c_int); 5] = [(What::Files, c"Attach files", c"Attach", 0), (What::Picture, c"Choose a picture", c"Choose", 0), (What::Program, c"Choose the game's program", c"Choose", 0), (What::Folder, c"Where downloads go", c"Choose", 2), (What::Save, c"Save as", c"Save", 1)];

/// The second copy (`--pick-files <kind> [folder] [name]`): shows the
/// window, prints the paths, each ended by a NUL.
pub fn child(args: &[String]) -> i32 {
    let (_, title, go, action) = KINDS[args.first().and_then(|a| a.parse::<usize>().ok()).unwrap_or(0).min(4)];
    unsafe {
        let g = |n: &CStr| sym(c"libgtk-3.so.0", n);
        let (Some(init), Some(new), Some(many), Some(run), Some(get), Some(dir), Some(name)) = (g(c"gtk_init_check"), g(c"gtk_file_chooser_native_new"), g(c"gtk_file_chooser_set_select_multiple"), g(c"gtk_native_dialog_run"), g(c"gtk_file_chooser_get_filenames"), g(c"gtk_file_chooser_set_current_folder"), g(c"gtk_file_chooser_set_current_name")) else { return NO_GTK };
        let init: extern "C" fn(*mut c_int, P) -> c_int = std::mem::transmute(init);
        let new: extern "C" fn(*const c_char, P, c_int, *const c_char, *const c_char) -> P = std::mem::transmute(new);
        let many: extern "C" fn(P, c_int) = std::mem::transmute(many);
        let run: extern "C" fn(P) -> c_int = std::mem::transmute(run);
        let get: extern "C" fn(P) -> *const [P; 2] = std::mem::transmute(get);
        let [dir, name]: [extern "C" fn(P, *const c_char) -> c_int; 2] = std::mem::transmute([dir, name]);
        if init(std::ptr::null_mut(), std::ptr::null_mut()) == 0 { return NO_GTK; }
        let d = new(title.as_ptr(), std::ptr::null_mut(), action, go.as_ptr(), c"Cancel".as_ptr());
        if title == KINDS[0].1 { many(d, 1); }
        for (a, f) in args.iter().skip(1).zip([dir, name]) { if let (false, Ok(c)) = (a.is_empty(), std::ffi::CString::new(a.as_str())) { f(d, c.as_ptr()); } }
        if run(d) != -3 { return 0; }
        let mut out = std::io::stdout();
        let mut l = get(d);
        while !l.is_null() { // a GSList: the path, then the next one
            let _ = out.write_all(CStr::from_ptr((*l)[0].cast()).to_bytes()).and_then(|_| out.write_all(b"\0"));
            l = (*l)[1].cast();
        }
        let _ = out.flush();
        0
    }
}

/// Asks (and waits). None chosen is an empty list; Err if there's no way to ask.
pub fn ask(what: What, folder: &str, name: &str) -> Result<Vec<PathBuf>, String> {
    let split = |b: &[u8], by: u8| b.split(move |c| *c == by).filter(|p| !p.is_empty()).map(|p| PathBuf::from(OsStr::from_bytes(p))).collect::<Vec<_>>();
    let run = |c: &mut Command| c.stdin(Stdio::null()).stderr(Stdio::null()).output().ok();
    let n = KINDS.iter().position(|k| k.0 == what).unwrap_or(0);
    let title = KINDS[n].1.to_str().unwrap_or("");
    if let Some(o) = std::env::current_exe().ok().and_then(|me| run(Command::new(me).args(["--pick-files", &n.to_string(), folder, name]))).filter(|o| o.status.success()) { return Ok(split(&o.stdout, 0)); }
    let at = if folder.is_empty() { String::new() } else { format!("{folder}/{name}") };
    let (mut z, mut k) = (Command::new("zenity"), Command::new("kdialog"));
    z.args(["--file-selection", "--separator=\n", &format!("--title={title}")]);
    if !at.is_empty() { z.arg(format!("--filename={at}")); }
    match what { What::Files => { z.arg("--multiple"); k.args(["--multiple", "--separate-output", "--getopenfilename"]); } What::Folder => { z.arg("--directory"); k.arg("--getexistingdirectory"); } What::Save => { z.args(["--save", "--confirm-overwrite"]); k.args(["--getsavefilename", &at]); } _ => { k.arg("--getopenfilename"); } }
    if let Some(o) = run(&mut z) { return Ok(split(&o.stdout, b'\n')); }
    if let Some(o) = run(&mut k) { return Ok(split(&o.stdout, b'\n')); }
    Err(format!("There's no file chooser here (GTK 3, zenity or kdialog).{}", if what == What::Files { " Drag files in, or copy and paste them" } else { "" }))
}
}
