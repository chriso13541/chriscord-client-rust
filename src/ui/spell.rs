//! Spelling, through Enchant: the desktop's own spell checker, with the
//! dictionaries you have installed. Opened only once you type something.

#[cfg(not(any(windows, target_os = "macos")))]
use super::pick::sym;
/// No Enchant to ask there: spelling isn't checked yet.
#[cfg(any(windows, target_os = "macos"))]
unsafe fn sym(_: &CStr, _: &CStr) -> Option<P> { None }
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ops::Range;

type P = *mut c_void;
const LIB: &CStr = c"libenchant-2.so.2";

#[derive(Default)]
pub struct Spell { tried: bool, dict: Option<P>, known: HashMap<String, bool>, pub mine: Vec<String> }

impl Spell {
    fn dict(&mut self) -> Option<P> {
        if !self.tried {
            self.tried = true;
            unsafe {
                let init: extern "C" fn() -> P = std::mem::transmute(sym(LIB, c"enchant_broker_init")?);
                let ask: extern "C" fn(P, *const c_char) -> P = std::mem::transmute(sym(LIB, c"enchant_broker_request_dict")?);
                let b = init();
                if b.is_null() { return None; }
                let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty()).unwrap_or_default();
                let lang = lang.split('.').next().unwrap_or("").to_string();
                self.dict = [lang.as_str(), lang.split('_').next().unwrap_or(""), "en_US"].iter().filter(|l| l.len() > 1 && **l != "POSIX").filter_map(|l| CString::new(*l).ok()).map(|l| ask(b, l.as_ptr())).find(|d| !d.is_null());
            }
        }
        self.dict
    }
    /// Whether this computer has a dictionary to check with.
    pub fn works(&mut self) -> bool { self.dict().is_some() }

    fn wrong(&mut self, w: &str) -> bool {
        if self.mine.iter().any(|m| m.eq_ignore_ascii_case(w)) { return false; }
        if let Some(k) = self.known.get(w) { return *k; }
        let Some(d) = self.dict() else { return false };
        let bad = unsafe { let check: extern "C" fn(P, *const c_char, isize) -> c_int = std::mem::transmute(match sym(LIB, c"enchant_dict_check") { Some(f) => f, None => return false }); check(d, w.as_ptr().cast(), w.len() as isize) > 0 };
        if self.known.len() > 4000 { self.known.clear(); }
        self.known.insert(w.into(), bad);
        bad
    }

    /// Where the misspelled words are. `at` is the caret: the word being
    /// typed isn't judged yet.
    pub fn check(&mut self, t: &str, at: usize, skip: &[String]) -> Vec<Range<usize>> {
        words(t).into_iter().filter(|r| r.end != at).filter(|r| { let w = &t[r.clone()]; !skip.iter().any(|s| s.eq_ignore_ascii_case(w)) && self.wrong(&w.replace('’', "'")) }).collect()
    }

    pub fn suggest(&mut self, w: &str) -> Vec<String> {
        let Some(d) = self.dict() else { return vec![] };
        unsafe {
            let (Some(f), Some(free)) = (sym(LIB, c"enchant_dict_suggest"), sym(LIB, c"enchant_dict_free_string_list")) else { return vec![] };
            let f: extern "C" fn(P, *const c_char, isize, *mut usize) -> *mut *mut c_char = std::mem::transmute(f);
            let free: extern "C" fn(P, *mut *mut c_char) = std::mem::transmute(free);
            let mut n = 0;
            let l = f(d, w.as_ptr().cast(), w.len() as isize, &mut n);
            if l.is_null() { return vec![]; }
            let v = (0..n.min(5)).map(|i| CStr::from_ptr(*l.add(i)).to_string_lossy().into_owned()).collect();
            free(d, l);
            v
        }
    }
}

/// The words worth checking: not links, names, emoji, code or anything with
/// digits in it.
fn words(t: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut code = false;
    let mut i = 0;
    for chunk in t.split_inclusive(char::is_whitespace) {
        let at = i;
        i += chunk.len();
        let ticks = chunk.matches('`').count();
        if code || ticks > 0 { if ticks % 2 == 1 { code = !code; } continue; }
        if chunk.contains("://") || chunk.starts_with(['@', '#', '/', ':']) || chunk.contains("::") || chunk.contains(|c: char| c.is_ascii_digit() || c == '_' || c == '\\') { continue; }
        let mut s = None;
        for (j, c) in chunk.char_indices().chain([(chunk.len(), ' ')]) {
            let on = c.is_alphabetic() || (matches!(c, '\'' | '’') && s.is_some());
            match (on, s) { (true, None) => s = Some(j), (false, Some(a)) => { let w = chunk[a..j].trim_end_matches(['\'', '’']); if w.chars().count() > 1 && w.chars().any(char::is_lowercase) && w.is_char_boundary(0) { out.push(at + a..at + a + w.len()); } s = None; } _ => {} }
        }
    }
    out
}

#[cfg(test)]
#[test]
fn what_is_checked() {
    let w = |t: &str| words(t).into_iter().map(|r| t[r].to_string()).collect::<Vec<_>>();
    assert_eq!(w("Hello, don't `let mut x` see https://a.b/zz @chris :wave: a1 NASA “quoted” it’s"), ["Hello", "don't", "see", "quoted", "it’s"]);
}
