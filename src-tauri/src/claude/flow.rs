//! A terminal's output on its way to the window, with a bound on what waits there.
//!
//! An event to a window is queued without limit when the window doesn't answer (a frozen WebView),
//! so a busy terminal would fill the memory of the computer. The tab that shows a terminal says how
//! far it got (`pty_ack`); from then on at most `HIGH` bytes are on their way:
//!
//! - The window is slower than the program: the program waits (its terminal is full), as in any
//!   terminal app. Nothing is dropped.
//! - The window doesn't get further for `STALL`: it's frozen, or its page is gone. The program goes
//!   on (an agent mustn't stop because nobody can look), its output goes to the scrollback and to
//!   the phones, and the window gets no more events. Once the window answers again it gets what it
//!   missed in one piece; what the scrollback no longer has is named on the screen, never dropped
//!   silently.
//!
//! While the window's page is hidden (`pty_hidden`) it draws slowly, so the program never waits for it:
//! it falls behind as soon as `HIGH` bytes are on their way, and catches up as soon as it has worked
//! through them, still hidden: its titles, bells and working / done state come from the output.
//!
//! A terminal no tab answers for (`devcat serve`, an older page) is sent as it comes.
use crate::events::Sink;
use base64::Engine;
use parking_lot::{Condvar, Mutex};
use serde_json::json;
use std::time::{Duration, Instant};

/// Recent output kept per terminal, so a phone attaching later sees the current screen.
const SCROLLBACK_MAX: usize = 1024 * 1024;
const SCROLLBACK_KEEP: usize = 512 * 1024;
/// Most output on its way to a window that answers.
pub const HIGH: u64 = 2 * 1024 * 1024;
/// A window that fell behind gets what it missed once this little is on its way (more than the
/// steps the page answers in, `outputAcks.ts`).
const LOW: u64 = HIGH / 4;
/// How long a program waits for a window that doesn't get any further.
const STALL: Duration = Duration::from_secs(10);

/// Where output goes: everywhere, only to the phones and other computers, only to the windows.
pub struct Outlet {
    pub all: Sink,
    pub taps: Sink,
    pub window: Sink,
}

impl Outlet {
    /// `all`, and what of it only the phones or only the windows get.
    pub fn everywhere(all: Sink) -> Outlet {
        Outlet { all, taps: crate::events::tap_sink(), window: crate::events::window_sink() }
    }
}

struct State {
    scrollback: Vec<u8>,
    /// Bytes output so far (what `scrollback` ends at).
    sent: u64,
    /// What the window was given, up to here.
    given: u64,
    /// What the window has taken, up to here. None: no tab answers for this terminal.
    acked: Option<u64>,
    /// The window stopped answering: it's given nothing until it does.
    behind: bool,
    /// The window's page is hidden.
    hidden: bool,
    /// The program ended or is being closed: nothing waits any more.
    draining: bool,
}

pub struct Flow {
    id: String,
    out: Outlet,
    stall: Duration,
    st: Mutex<State>,
    moved: Condvar,
}

impl Flow {
    /// `shown`: output from before (a terminal of the host, taken over).
    pub fn new(id: String, out: Outlet, shown: Vec<u8>) -> Flow {
        // (the host's window is DevCat, which itself waits up to `STALL` for its own)
        let stall = if super::host::is_host() { STALL * 6 } else { STALL };
        let sent = shown.len() as u64;
        Flow { id, out, stall, st: Mutex::new(State { scrollback: shown, sent, given: sent, acked: None, behind: false, hidden: false, draining: false }), moved: Condvar::new() }
    }

    fn event(&self, data: &[u8], end: u64) -> serde_json::Value {
        json!({ "id": self.id, "data": base64::engine::general_purpose::STANDARD.encode(data), "end": end })
    }

    /// The next output. Blocks while the window has `HIGH` bytes to go through, for as long as it
    /// gets further (see `STALL`).
    pub fn push(&self, data: &[u8]) {
        let mut st = self.st.lock();
        let (mut last, mut since) = (st.acked, Instant::now());
        while !st.behind && !st.draining && st.acked.is_some_and(|a| st.given.saturating_sub(a) > HIGH) {
            if st.acked != last {
                (last, since) = (st.acked, Instant::now());
            }
            let left = if st.hidden { Duration::ZERO } else { self.stall.saturating_sub(since.elapsed()) };
            if left.is_zero() {
                st.behind = true;
                break;
            }
            self.moved.wait_for(&mut st, left);
        }
        st.scrollback.extend_from_slice(data);
        st.sent += data.len() as u64;
        if st.scrollback.len() > SCROLLBACK_MAX {
            let cut = st.scrollback.len() - SCROLLBACK_KEEP;
            st.scrollback.drain(..cut);
        }
        let ev = self.event(data, st.sent);
        // (sent under the lock, so a window that catches up meanwhile gets it once and in order)
        if st.behind {
            (self.out.taps)("pty-output", ev);
        } else {
            st.given = st.sent;
            (self.out.all)("pty-output", ev);
        }
    }

    /// The window has taken the output up to `end` (also: a tab showed a snapshot that ends there).
    /// True when it had fallen behind so far that part of the output is gone: the program should
    /// draw its screen again.
    pub fn ack(&self, end: u64) -> bool {
        let mut st = self.st.lock();
        let end = end.min(st.sent).max(st.acked.unwrap_or(0));
        st.acked = Some(end);
        st.given = st.given.max(end);
        // a window that fell behind and has little left to go through gets what it missed
        let lost = st.behind && st.given.saturating_sub(end) <= LOW && self.catch_up(&mut st);
        self.moved.notify_all();
        lost
    }

    /// The window's page was hidden or shown.
    pub fn set_hidden(&self, hidden: bool) {
        self.st.lock().hidden = hidden;
        self.moved.notify_all();
    }

    /// `show` the output kept to a window that attaches, which answers from here on. Nothing comes between
    /// that and the next output.
    pub fn attach(&self, show: impl FnOnce(&[u8], u64)) {
        let mut st = self.st.lock();
        (st.acked, st.behind, st.hidden, st.given) = (Some(st.sent), false, false, st.sent);
        show(&st.scrollback, st.sent);
        self.moved.notify_all();
    }

    /// No tab shows the terminal any more: nobody to wait for.
    pub fn detach(&self) {
        let mut st = self.st.lock();
        (st.acked, st.behind, st.hidden, st.given) = (None, false, false, st.sent);
        self.moved.notify_all();
    }

    /// The program ended or is being closed: its last output must get through (on Windows the
    /// console only closes once it's read), so nothing waits from here on.
    pub fn drain(&self) {
        self.st.lock().draining = true;
        self.moved.notify_all();
    }

    /// There's no more output: a window that fell behind gets the rest now, before `pty-exit`.
    pub fn finish(&self) {
        let mut st = self.st.lock();
        if st.behind {
            self.catch_up(&mut st);
        }
    }

    /// Give the window what it missed; true when the scrollback no longer has all of it.
    fn catch_up(&self, st: &mut State) -> bool {
        let missed = st.sent - st.given;
        st.behind = false;
        st.given = st.sent;
        if missed == 0 {
            return false;
        }
        let have = st.scrollback.len() as u64;
        if missed <= have {
            let ev = self.event(&st.scrollback[(have - missed) as usize..], st.sent);
            (self.out.window)("pty-output", ev);
            return false;
        }
        // cancel a cut-off escape sequence and reset the modes, but keep what's on the screen and
        // above it (a full reset would erase the history the user has)
        let mut data = format!("\x18\x1b[!p\x1b[0m\r\n\x1b[2m[DevCat: this window was hidden or did not answer. {} KB of earlier output is not shown.]\x1b[0m\r\n", (missed - have).div_ceil(1024)).into_bytes();
        data.extend_from_slice(&st.scrollback);
        let ev = self.event(&data, st.sent);
        (self.out.window)("pty-output", ev);
        true
    }

    pub fn scrollback(&self) -> Vec<u8> {
        self.st.lock().scrollback.clone()
    }

    /// The output kept, and how many bytes of output it ends at: a window attaching later skips the
    /// `pty-output` events the snapshot already has.
    pub fn snapshot(&self) -> (Vec<u8>, u64) {
        let st = self.st.lock();
        (st.scrollback.clone(), st.sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    type Got = Arc<Mutex<Vec<u8>>>;

    /// A flow, and what reached the window and the phones.
    fn flow(stall: Duration) -> (Arc<Flow>, Got, Got) {
        let (win, tap) = (Got::default(), Got::default());
        let to = |to: Vec<Got>| -> Sink {
            Arc::new(move |_, v| {
                let d = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap();
                to.iter().for_each(|t| t.lock().extend_from_slice(&d));
            })
        };
        let out = Outlet { all: to(vec![win.clone(), tap.clone()]), taps: to(vec![tap.clone()]), window: to(vec![win.clone()]) };
        let mut f = Flow::new("t".into(), out, vec![]);
        f.stall = stall;
        (Arc::new(f), win, tap)
    }

    /// `n` bytes that tell where they are.
    fn bytes(from: usize, n: usize) -> Vec<u8> {
        (from..from + n).map(|i| b'a' + (i / 7 % 26) as u8).collect()
    }

    const CHUNK: usize = 16 * 1024;

    /// Pushes chunks from another thread until `total`.
    fn program(f: &Arc<Flow>, total: usize) -> std::thread::JoinHandle<()> {
        let f = f.clone();
        std::thread::spawn(move || {
            for at in (0..total).step_by(CHUNK) {
                f.push(&bytes(at, CHUNK));
            }
            f.finish();
        })
    }

    #[test]
    fn a_slow_window_holds_the_program_and_loses_nothing() {
        let (f, win, tap) = flow(Duration::from_secs(20));
        f.ack(0);
        let total = 10 * 1024 * 1024;
        let p = program(&f, total);
        let mut taken = 0;
        while taken < total {
            std::thread::sleep(Duration::from_millis(1));
            let got = win.lock().len();
            assert!((got - taken) as u64 <= HIGH + CHUNK as u64, "{} bytes on their way", got - taken);
            taken += (got - taken).min(128 * 1024);
            f.ack(taken as u64);
        }
        p.join().unwrap();
        assert!(*win.lock() == bytes(0, total), "every byte, in order");
        assert!(*tap.lock() == bytes(0, total));
    }

    #[test]
    fn a_frozen_window_stops_neither_the_program_nor_the_phones() {
        let (f, win, tap) = flow(Duration::from_millis(50));
        f.ack(0);
        // (it misses less than the scrollback always has)
        let total = HIGH as usize + 20 * CHUNK;
        program(&f, total).join().unwrap(); // (`finish` gives the window the rest)
        assert!(*tap.lock() == bytes(0, total), "the phones got everything");
        assert!(*win.lock() == bytes(0, total), "what the scrollback has is given without a gap");
    }

    #[test]
    fn a_window_that_answers_again_gets_what_it_missed_or_is_told() {
        let (f, win, tap) = flow(Duration::from_millis(50));
        f.ack(0);
        let total = 8 * 1024 * 1024;
        for at in (0..total).step_by(CHUNK) {
            f.push(&bytes(at, CHUNK));
        }
        let given = win.lock().len();
        assert!(given as u64 <= HIGH + CHUNK as u64, "a frozen window's queue stays bounded: {given}");
        // it works through its queue: nothing new until it's nearly done
        assert!(!f.ack(given as u64 / 4));
        assert_eq!(win.lock().len(), given);
        assert!(f.ack(given as u64), "part of the output is gone: the program should redraw");
        let screen = win.lock()[given..].to_vec();
        let (sb, end) = f.snapshot();
        assert_eq!(end, total as u64);
        assert!(screen.ends_with(&sb), "the scrollback follows");
        let said = String::from_utf8_lossy(&screen[..screen.len() - sb.len()]).into_owned();
        assert!(said.starts_with("\x18\x1b[!p") && !said.contains("\x1bc") && said.contains(&format!("{} KB of earlier output is not shown", (total - given - sb.len()) / 1024)), "{said:?}");
        // and it's live again
        f.ack(end);
        f.push(b"next");
        assert!(win.lock().ends_with(b"next") && tap.lock().ends_with(b"next"));
    }

    #[test]
    fn a_hidden_window_holds_nothing_up_and_is_still_fed() {
        let (f, win, tap) = flow(Duration::from_secs(60));
        f.ack(0);
        // one that waits already goes on when the page is hidden
        let total = HIGH as usize + 20 * CHUNK;
        let p = program(&f, total - CHUNK);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!p.is_finished(), "the program waits");
        let t = Instant::now();
        f.set_hidden(true);
        while tap.lock().len() < total - CHUNK {
            assert!(t.elapsed() < Duration::from_secs(20), "still waiting");
            std::thread::sleep(Duration::from_millis(5));
        }
        p.join().unwrap(); // (`finish` gives the window the rest)
        assert!(*win.lock() == bytes(0, total - CHUNK));
        // hidden and behind again: draining its queue brings the rest, so titles and bells arrive
        f.ack(f.snapshot().1);
        for at in (total - CHUNK..2 * total).step_by(CHUNK) {
            f.push(&bytes(at, CHUNK));
        }
        let given = f.st.lock().given;
        let had = win.lock().len();
        assert!(!f.ack(given), "the scrollback still has all of it");
        assert!(win.lock().len() > had);
        assert!(*win.lock() == *tap.lock(), "without a gap");
    }

    #[test]
    fn a_reloaded_page_goes_on_from_its_snapshot() {
        let (f, win, _) = flow(Duration::from_millis(20));
        f.ack(0);
        for at in (0..4 * 1024 * 1024).step_by(CHUNK) {
            f.push(&bytes(at, CHUNK));
        }
        // the page is gone; the new one shows the snapshot and answers with its end
        let (_, end) = f.snapshot();
        win.lock().clear();
        assert!(!f.ack(end));
        assert!(win.lock().is_empty(), "nothing twice");
        f.push(b"live");
        assert_eq!(*win.lock(), b"live");
    }

    #[test]
    fn nothing_waits_without_a_viewer_or_once_it_closes() {
        let quick = |f: &Arc<Flow>| {
            let t = Instant::now();
            for at in (0..5 * 1024 * 1024).step_by(CHUNK) {
                f.push(&bytes(at, CHUNK));
            }
            assert!(t.elapsed() < Duration::from_secs(20), "waited {:?}", t.elapsed());
        };
        let (never, win, _) = flow(Duration::from_secs(60));
        quick(&never);
        assert_eq!(win.lock().len(), 5 * 1024 * 1024, "sent as it comes");
        let (left, ..) = flow(Duration::from_secs(60));
        left.ack(0);
        left.detach();
        quick(&left);
        // one that waits already goes on when the terminal is closed
        let (closed, ..) = flow(Duration::from_secs(60));
        closed.ack(0);
        let p = program(&closed, 5 * 1024 * 1024);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!p.is_finished(), "the program waits");
        closed.drain();
        p.join().unwrap();
        // a page can't claim more than there is
        closed.ack(u64::MAX);
        assert_eq!(closed.st.lock().acked, Some(5 * 1024 * 1024));
    }
}
