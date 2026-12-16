//! Whether a later gloss is out: how often it is asked, and where the answer is remembered for
//! the next runs.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::release::{self, Version};

/// Is how long an answer is good for, in nanoseconds: a day.
const GOOD_FOR_NS: i128 = 24 * 60 * 60 * 1_000_000_000;

/// Is the directory of the answer in the home directory. It is not `.gloss`: that one would
/// make the home directory a connected project.
const CACHE_DIR: &str = if cfg!(windows) {
    "AppData/Local/gloss"
} else {
    ".cache/gloss"
};
/// Is the file of the answer: when it was got, in nanoseconds, then the later version, if any.
const ANSWER_FILE: &str = "latest";

/// Is the question whether a later gloss is out.
pub struct News {
    /// Is the later version, as far as it is known.
    later: Option<Version>,
    /// Is where the answer comes when it was asked in this run; nothing comes after a failure,
    /// and the next run asks again.
    answer: Receiver<Option<Version>>,
}

impl News {
    /// Takes the remembered answer, and asks anew in the background when there is none or it is
    /// older than a day. Never fails and never waits: without the network there is no news.
    pub fn ask(fs: &impl Fs, clock: &impl Clock, programs: impl Programs + Send + 'static) -> News {
        let (sender, answer) = mpsc::channel();
        let remembered = remembered(fs);

        // An answer from the future is of a clock that was wrong.
        let now = clock.now_ns();
        let good =
            remembered.is_some_and(|(at, _)| at <= now && now.saturating_sub(at) < GOOD_FOR_NS);
        if !good {
            thread::spawn(move || {
                if let Ok(later) = release::newer(&programs) {
                    let _ = sender.send(later);
                }
            });
        }

        News {
            // gloss may have been updated since.
            later: remembered
                .and_then(|(_, later)| later)
                .filter(|later| *later > Version::current()),
            answer,
        }
    }

    /// Returns the later version that is out, as far as it is known now; an answer that came
    /// since the last call is remembered.
    pub fn later(&mut self, fs: &impl Fs, clock: &impl Clock) -> Option<Version> {
        if let Ok(later) = self.answer.try_recv() {
            self.later = later;
            remember(fs, clock.now_ns(), later);
        }

        self.later
    }
}

/// Returns the remembered answer: when it was got and the later version; `None` when there is
/// none or it cannot be read.
fn remembered(fs: &impl Fs) -> Option<(i128, Option<Version>)> {
    let bytes = fs.read(&cache_dir(fs)?.join(ANSWER_FILE)).ok()??;
    let text = String::from_utf8(bytes).ok()?;
    let mut words = text.split_whitespace();

    Some((
        words.next()?.parse().ok()?,
        words.next().and_then(Version::parse),
    ))
}

/// Remembers the answer `later` got at `now_ns`. A failure is not reported: the next run asks
/// again.
fn remember(fs: &impl Fs, now_ns: i128, later: Option<Version>) {
    let Some(dir) = cache_dir(fs) else {
        return;
    };
    let later = later.map_or_else(String::new, |later| format!(" {later}"));

    let _ = fs.create_dir_all(&dir);
    let _ = fs.write(
        &dir.join(ANSWER_FILE),
        format!("{now_ns}{later}\n").as_bytes(),
    );
}

/// Returns the directory of the answer; `None` when the home directory is not known.
fn cache_dir(fs: &impl Fs) -> Option<PathBuf> {
    Some(fs.home_dir().ok()?.join(CACHE_DIR))
}
