//! Whether a server runs an official, up to date chriscord-server. It says
//! which commit it was built from; the official history comes with the app
//! (tools/server-commits.sh), so nobody has to be asked. It's the server's
//! own word, though: one set on lying could name any official commit.

const HISTORY: &str = include_str!("../assets/server-commits.txt");
const OLD: i64 = 30 * 86400;

#[derive(Debug, PartialEq)]
pub enum Is { Current, /** How many updates, and how many days. */ Behind(usize, i64), Outdated(usize, i64), Unofficial, /** Made after the newest this app knows about. */ Newer }

pub fn check(commit: &str, made: Option<i64>) -> Is { look(HISTORY, commit, made) }
fn look(history: &str, commit: &str, made: Option<i64>) -> Is {
    let all: Vec<(&str, i64)> = history.lines().filter_map(|l| { let (c, t) = l.split_once(' ')?; Some((c, t.parse().ok()?)).filter(|_| c.len() == 40) }).collect();
    let Some(newest) = all.first().map(|c| c.1) else { return Is::Newer };
    match all.iter().position(|c| c.0.eq_ignore_ascii_case(commit.trim())) {
        Some(0) => Is::Current,
        Some(n) => { let gap = (newest - all[n].1).max(0); if gap >= OLD { Is::Outdated(n, gap / 86400) } else { Is::Behind(n, gap / 86400) } }
        None if made.is_some_and(|t| t > newest) => Is::Newer,
        None => Is::Unofficial,
    }
}
/// "3 days", "2 weeks", "4 months".
pub fn days(n: i64) -> String {
    let (n, w) = if n < 1 { return "less than a day".into() } else if n < 14 { (n, "day") } else if n < 60 { ((n as f64 / 7.0).round() as i64, "week") } else { ((n as f64 / 30.0).round() as i64, "month") };
    format!("{n} {w}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
#[test]
fn builds() {
    let c = |n: u8| format!("{n:02x}").repeat(20);
    let h = format!("# main\n{} 10000000\n{} 9900000\n{} 100\n", c(3), c(2), c(1));
    assert_eq!(look(&h, &c(3), None), Is::Current);
    assert_eq!(look(&h, &c(2).to_uppercase(), None), Is::Behind(1, 1));
    assert_eq!(look(&h, &c(1), None), Is::Outdated(2, 115));
    assert_eq!((look(&h, &c(9), Some(10000001)), look(&h, &c(9), Some(5)), look(&h, "", None)), (Is::Newer, Is::Unofficial, Is::Unofficial));
    assert_eq!((days(0), days(1), days(13), days(21), days(115)), ("less than a day".into(), "1 day".into(), "13 days".into(), "3 weeks".into(), "4 months".into()));
    let newest = HISTORY.lines().find(|l| !l.starts_with('#')).unwrap().split(' ').next().unwrap();
    assert_eq!(check(newest, None), Is::Current);
}
