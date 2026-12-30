//! What the app did, line by line, for finding out why something went wrong. The last lines
//! are kept in memory for the window, and all of them in a file on this computer.
use crate::models::data_dir;
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

const KEPT: usize = 5000;

#[derive(Default)]
struct Log {
    lines: VecDeque<String>,
    /// Lines ever written, so that a reader can tell that there is something new.
    count: usize,
    file: Option<File>,
}
static LOG: Mutex<Option<Log>> = Mutex::new(None);
static BEGUN: OnceLock<Instant> = OnceLock::new();

fn log() -> MutexGuard<'static, Option<Log>> {
    let mut l = LOG.lock().unwrap_or_else(|e| e.into_inner());
    l.get_or_insert_with(Log::default);
    l
}
/// The window's log. An agent's server writes its own beside it, `path().with_file_name(AGENTS)`.
pub fn path() -> PathBuf {
    data_dir().join("log.txt")
}
pub const AGENTS: &str = "log-agents.txt";
/// Starts the file, with the run before this one kept beside it. Also notes when a part of the
/// app breaks off.
pub fn open(who: &str, to: PathBuf) {
    let _ = std::fs::create_dir_all(data_dir());
    let _ = std::fs::rename(&to, to.with_extension("before.txt"));
    log().as_mut().unwrap().file = File::create(to).ok();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    note(format!("{who} {}, {} {}, {cores} cores, {:.0} GB memory", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, memory().1 as f64 / 1e9));
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        note(format!("BROKE OFF: {p}"));
        usual(p);
    }));
}
/// In use and there, in bytes.
pub fn memory() -> (u64, u64) {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    (s.used_memory(), s.total_memory())
}

pub fn note(text: impl AsRef<str>) {
    let t = BEGUN.get_or_init(Instant::now).elapsed().as_secs_f64();
    let mut l = log();
    let l = l.as_mut().unwrap();
    for part in text.as_ref().lines() {
        let line = format!("{:02}:{:04.1}  {part}", (t / 60.0) as u64, t % 60.0);
        if let Some(f) = &mut l.file {
            let _ = writeln!(f, "{line}");
        }
        if l.lines.len() == KEPT {
            l.lines.pop_front();
        }
        l.lines.push_back(line);
        l.count += 1;
    }
}
/// The last `most` lines.
pub fn tail(most: usize) -> Vec<String> {
    let l = log();
    let l = l.as_ref().unwrap();
    l.lines.iter().skip(l.lines.len().saturating_sub(most)).cloned().collect()
}
pub fn count() -> usize {
    log().as_ref().unwrap().count
}
/// Empties what is shown. The file keeps everything.
pub fn clear() {
    let mut l = log();
    let l = l.as_mut().unwrap();
    l.lines.clear();
    l.count += 1;
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_the_last_lines_in_order() {
        super::note("one\ntwo");
        super::note("three");
        let t = super::tail(5000);
        let at = |w: &str| t.iter().position(|l| l.ends_with(w)).unwrap();
        assert!(at("one") < at("two") && at("two") < at("three") && super::count() >= 3);
    }
}
