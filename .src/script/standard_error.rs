//! A script runtime's standard error, drained while the runtime runs.
//!
//! A runtime that says more on its standard error than the pipe holds
//! blocks until someone reads it, and a runtime blocked there never answers
//! the Message it was handed. So one thread of its own reads the pipe from
//! the start to its end, keeps the last 64 KiB and counts what it dropped
//! before them: a runtime may say as much as it likes, and what it said
//! last is there, bounded, when it ends (ADR-0066, amendment 2026-11-19).
//!
//! The drain ends when the pipe does, which is when every process holding
//! its writing end has ended: a process the script started inherits it, so
//! the runtime's whole tree is ended before the drain is joined
//! (`process_tree`). The drain is joined where its last words are asked,
//! and a drain that panicked is told there; dropped, it is let go to end
//! with its pipe, never waited for (a drop neither blocks nor fails).

use std::any::Any;
use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use xcore::lock::Locked;

use crate::TransformError;

/// How much of what a runtime said is kept: the last 64 KiB.
const KEPT: usize = 64 * 1024;

/// What one read takes from the pipe at most.
const PIECE: usize = 8 * 1024;

/// A runtime's standard error and the one thread draining it. Dropped
/// without its last words asked, the drain is let go: it ends with its
/// pipe once the runtime's tree has ended.
pub(super) struct StandardError {
    tail: Arc<Mutex<Tail>>,
    drain: Option<JoinHandle<()>>,
}

impl StandardError {
    /// `said` drained by a thread of its own until it ends.
    ///
    /// # Errors
    /// The thread cannot be started.
    pub(super) fn drained(said: impl Read + Send + 'static) -> std::io::Result<Self> {
        let tail = Arc::new(Mutex::new(Tail::default()));
        let kept = Arc::clone(&tail);
        let drain = std::thread::Builder::new()
            .name("xmip-script-standard-error".to_string())
            .spawn(move || drain(said, &kept))?;
        Ok(Self {
            tail,
            drain: Some(drain),
        })
    }

    /// What the runtime said last, read once its standard error has ended,
    /// so it is asked once the runtime is reaped. The bytes dropped before
    /// the last 64 KiB are counted, in words, in front of them; a drain
    /// that panicked says so after what it kept.
    pub(super) fn last_words(&mut self) -> String {
        let stopped = self.stop();
        let Tail { mut kept, dropped } = std::mem::take(&mut *self.tail.locked());
        let kept = kept.make_contiguous();
        // Where bytes were dropped the kept ones may start inside a
        // character: they start at the next one, the rest counted dropped.
        let inside = if dropped == 0 {
            0
        } else {
            kept.iter()
                .take(3)
                .take_while(|byte| **byte & 0xC0 == 0x80)
                .count()
        };
        let said = String::from_utf8_lossy(kept.get(inside..).unwrap_or_default());
        let said = said.trim();
        let dropped = dropped.saturating_add(inside as u64);
        let words = match (dropped, said.is_empty()) {
            (0, true) => "it ended without a word".into(),
            (0, false) => said.to_string(),
            (dropped, _) => format!("({dropped} earlier bytes dropped) {said}"),
        };
        match stopped {
            Ok(()) => words,
            Err(panicked) => format!("{words}; {panicked}"),
        }
    }

    /// What the drain keeps, watched without holding it: once the drain is
    /// joined and this dropped, nothing is left to watch.
    #[cfg(test)]
    pub(super) fn watched(&self) -> std::sync::Weak<Mutex<Tail>> {
        Arc::downgrade(&self.tail)
    }

    /// The drain joined, once its pipe has ended; a drain joined already
    /// is not joined again.
    ///
    /// # Errors
    /// The drain panicked: what it kept until then stays to be read.
    fn stop(&mut self) -> Result<(), TransformError> {
        let Some(drain) = self.drain.take() else {
            return Ok(());
        };
        drain.join().map_err(|payload| {
            TransformError::new(format!(
                "the drain of its standard error panicked: {}",
                panic_words(&*payload)
            ))
        })
    }
}

/// What a panic said, where it said it in words.
fn panic_words(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("it said nothing in words")
}

/// The last [`KEPT`] bytes a runtime said, and how many came before them.
#[derive(Default)]
pub(super) struct Tail {
    kept: VecDeque<u8>,
    dropped: u64,
}

impl Tail {
    fn keep(&mut self, piece: &[u8]) {
        self.kept.extend(piece);
        let beyond = self.kept.len().saturating_sub(KEPT);
        if beyond > 0 {
            self.kept.drain(..beyond);
            self.dropped = self
                .dropped
                .saturating_add(u64::try_from(beyond).unwrap_or(u64::MAX));
        }
    }
}

/// `said` read to its end, a piece at a time, into `tail`. A read that
/// fails, or says it read more than the piece holds, ends the drain as the
/// pipe's end does.
fn drain(mut said: impl Read, tail: &Mutex<Tail>) {
    let mut piece = [0u8; PIECE];
    loop {
        match said.read(&mut piece) {
            Ok(0) => return,
            Ok(read) => match piece.get(..read) {
                Some(read) => tail.locked().keep(read),
                None => return,
            },
            Err(failed) if failed.kind() == ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(non_snake_case, reason = "KiB is spelled as the unit is")]
    fn the_last_words_keep_64_KiB_count_the_rest_and_start_on_a_character() {
        // 1 MiB of 'x', then a character of two bytes straddling the cut.
        let mut said = vec![b'x'; 1024 * 1024];
        said.extend("é".as_bytes());
        said.extend(vec![b'y'; KEPT - 1]);
        let mut errors = StandardError::drained(std::io::Cursor::new(said))
            .expect("the drain's thread should start");
        let words = errors.last_words();
        let dropped = 1024 * 1024 + 2;
        assert_eq!(
            words,
            format!("({dropped} earlier bytes dropped) {}", "y".repeat(KEPT - 1))
        );
    }

    #[test]
    fn a_runtime_that_said_nothing_ended_without_a_word() {
        let mut errors =
            StandardError::drained(std::io::empty()).expect("the drain's thread should start");
        assert_eq!(errors.last_words(), "it ended without a word");
    }

    /// A standard error whose read panics, as a drain that panicked would.
    struct Panicking;

    impl Read for Panicking {
        #[expect(
            clippy::panic_in_result_fn,
            reason = "the read stands for a drain that panics, which the test tells"
        )]
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("a read that should never be made")
        }
    }

    #[test]
    fn a_drain_that_panicked_is_told_in_the_last_words() {
        let mut errors =
            StandardError::drained(Panicking).expect("the drain's thread should start");
        let words = errors.last_words();
        assert_eq!(
            words,
            "it ended without a word; the drain of its standard error panicked: a read that \
             should never be made"
        );
    }
}
