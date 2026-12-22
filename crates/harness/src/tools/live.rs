//! What a running command prints, while it runs. The tool says it as it reads it ([`Live::say`]);
//! the agent passes it on in pieces at most every [`EVERY`] ([`crate::AgentEvent::ToolProgress`]).
//! Only the end of a burst is kept, so a command that prints megabytes a second costs neither the
//! memory nor the chat anything.
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// The least time between two pieces of one call's output.
pub const EVERY: Duration = Duration::from_millis(100);

/// The most characters (bytes) of one piece: more than the lines a chat shows.
pub const PIECE: usize = 4_000;

/// The end of the output kept for a call that's cut short (stopped, out of time): its result.
const LAST_WORDS: usize = 20_000;

/// Marks where a burst was cut.
const CUT: &str = "[…]\n";

#[derive(Default)]
struct Said {
    /// Not passed on yet.
    fresh: String,
    /// The end of all of it.
    tail: String,
    cut: bool,
}

/// One call's output so far. A default one hears nothing (nobody watches).
#[derive(Clone, Default)]
pub struct Live(Option<Arc<(Mutex<Said>, Notify)>>);

/// Keep the last `max` bytes of `s`, from the start of a line when there's one near.
fn keep_end(s: &mut String, max: usize) {
    let mut at = s.len() - max;
    while !s.is_char_boundary(at) {
        at += 1;
    }
    if let Some(n) = s[at..].find('\n').filter(|n| *n < max / 2) {
        at += n + 1;
    }
    s.drain(..at);
}

impl Live {
    pub fn new() -> Live {
        Live(Some(Arc::default()))
    }

    pub fn say(&self, text: &str) {
        let Some(l) = self.0.as_deref().filter(|_| !text.is_empty()) else { return };
        {
            let mut s = l.0.lock().unwrap_or_else(|e| e.into_inner());
            s.fresh.push_str(text);
            if s.fresh.len() > PIECE {
                keep_end(&mut s.fresh, PIECE);
                s.fresh.insert_str(0, CUT);
            }
            s.tail.push_str(text);
            // (twice as much between two cuts, so a chatty command doesn't move it every time)
            if s.tail.len() > 2 * LAST_WORDS {
                keep_end(&mut s.tail, LAST_WORDS);
                s.cut = true;
            }
        }
        l.1.notify_one();
    }

    /// What was said since the last piece, once there's something.
    pub async fn piece(&self) -> String {
        let Some(l) = self.0.as_deref() else { return std::future::pending().await };
        loop {
            let fresh = std::mem::take(&mut l.0.lock().unwrap_or_else(|e| e.into_inner()).fresh);
            if !fresh.is_empty() {
                return fresh;
            }
            l.1.notified().await;
        }
    }

    /// The end of what was said, for a call that didn't get to its result, followed by `why`.
    pub fn cut_short(&self, why: &str) -> String {
        let Some(l) = self.0.as_deref() else { return why.to_string() };
        let mut s = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.tail.trim().is_empty() {
            return why.to_string();
        }
        if s.tail.len() > LAST_WORDS {
            keep_end(&mut s.tail, LAST_WORDS);
            s.cut = true;
        }
        format!("{}{}\n{why}", if s.cut { "[… the start isn't kept …]\n" } else { "" }, s.tail.trim_end())
    }
}

/// Bytes as they come from a pipe, as text: a character cut in two waits for its other half.
#[derive(Default)]
pub struct Decoder(Vec<u8>);

impl Decoder {
    pub fn text(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        // (an incomplete character is at most the last three bytes)
        let whole = match std::str::from_utf8(&self.0) {
            Ok(_) => self.0.len(),
            Err(_) => {
                let from = self.0.len().saturating_sub(3);
                (from..self.0.len()).find(|&i| matches!(std::str::from_utf8(&self.0[i..]), Err(e) if e.error_len().is_none() && e.valid_up_to() == 0)).unwrap_or(self.0.len())
            }
        };
        let rest = self.0.split_off(whole);
        String::from_utf8_lossy(&std::mem::replace(&mut self.0, rest)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pieces_hold_what_came_since_the_last_and_only_the_end_of_a_burst() {
        let l = Live::new();
        l.say("a");
        l.say("b\n");
        assert_eq!(l.piece().await, "ab\n");
        for n in 0..10_000 {
            l.say(&format!("line {n}\n"));
        }
        let p = l.piece().await;
        assert!(p.len() <= PIECE + CUT.len() && p.starts_with("[…]\nline ") && p.ends_with("line 9999\n"), "{}", p.len());
        assert!(tokio::time::timeout(Duration::from_millis(20), l.piece()).await.is_err(), "nothing new: it waits");
        let last = l.cut_short("Stopped.");
        assert!(last.starts_with("[… the start isn't kept …]\nline ") && last.ends_with("line 9999\nStopped.") && last.len() < LAST_WORDS + 100);
        // nothing said, or nobody listening
        assert_eq!(Live::new().cut_short("Stopped."), "Stopped.");
        Live::default().say("x");
        assert_eq!(Live::default().cut_short("Stopped."), "Stopped.");
    }

    #[test]
    fn a_character_cut_in_two_waits_for_the_rest() {
        let mut d = Decoder::default();
        let all = "é🙂x".as_bytes();
        let text: String = all.iter().map(|b| d.text(&[*b])).collect();
        assert_eq!(text, "é🙂x");
        // what isn't UTF-8 at all still comes through
        assert_eq!(d.text(&[b'a', 0xFF, b'b']), "a\u{FFFD}b");
    }
}
