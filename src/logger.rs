//! A tiny stderr logger: `YYYY-MM-DD HH:MM:SS LEVEL target: message`.
//!
//! Trace is never enabled (librespot's OAuth crate logs token responses at
//! trace level), and libraries other than librespot only log warnings.

use crate::cli::Verbosity;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::io::Write;

struct Logger {
    own: LevelFilter,
}

static LOGGER: std::sync::OnceLock<Logger> = std::sync::OnceLock::new();

fn ours(target: &str) -> bool {
    target.starts_with("niruspot") || target.starts_with("librespot")
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        if m.level() == Level::Trace {
            return false;
        }
        if ours(m.target()) {
            m.level() <= self.own
        } else {
            m.level() <= Level::Warn
        }
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!(
            "{} {:<5} {}: {}\n",
            timestamp(),
            r.level(),
            short_target(r.target()),
            r.args()
        );
        // One write per line, so lines from several threads never mix.
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }

    fn flush(&self) {}
}

fn short_target(t: &str) -> &str {
    t.split("::").next().unwrap_or(t)
}

pub fn init(v: Verbosity) {
    let own = match v {
        Verbosity::Quiet => LevelFilter::Warn,
        Verbosity::Normal => LevelFilter::Info,
        Verbosity::Verbose => LevelFilter::Debug,
    };
    let _ = log::set_logger(LOGGER.get_or_init(|| Logger { own }));
    log::set_max_level(LevelFilter::Debug);
}

/// Local wall-clock time without a date crate.
fn timestamp() -> String {
    let mut t: libc::time_t = 0;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::time(&mut t);
        libc::localtime_r(&t, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}
