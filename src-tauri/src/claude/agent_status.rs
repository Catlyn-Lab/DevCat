//! The status of a terminal's agent CLI that writes it into its output (Antigravity, `notify::osc`),
//! as the status and notifications Claude Code's hooks give. Followed by the DevCat that tells the
//! user: a terminal in the terminal host (`host/`) is followed by the DevCat attached to it, the host
//! itself only passes its output on.
use super::pty::PtyInfo;
use crate::notify::osc::{Report, Scanner, State};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// `agy` says it needs a sign in for a moment each time it starts: told only if it stays.
const SIGN_IN_HOLD: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct Who {
    id: String,
    cwd: String,
}

pub(super) struct Reports {
    who: Who,
    scanner: Scanner,
    /// Counts the reports: one held back is dropped when another came.
    latest: Arc<AtomicU64>,
}

/// Does this terminal's program report its status this way? Only on this computer: DevCat asks for it
/// there (`pty::open`), and a host's output isn't believed.
pub(super) fn reports(info: &PtyInfo) -> bool {
    info.agent_kind.as_deref() == Some("antigravity") && super::remote::Target::parse(&info.cwd).is_none()
}

impl Reports {
    pub(super) fn for_terminal(info: &PtyInfo) -> Option<Reports> {
        (!super::host::is_host() && reports(info)).then(|| Reports { who: Who { id: info.id.clone(), cwd: info.cwd.clone() }, scanner: Scanner::default(), latest: Default::default() })
    }

    /// The output of a terminal taken over (the terminal host): where it is now, without news.
    pub(super) fn restore(&mut self, shown: &[u8]) {
        if let Some(r) = self.scanner.feed(shown, "antigravity").pop() {
            apply(&self.who, &r, false);
        }
    }

    pub(super) fn feed(&mut self, output: &[u8]) {
        for r in self.scanner.feed(output, "antigravity") {
            let n = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
            if r.state == State::Blocked && r.kind.as_deref() == Some("auth") {
                let (who, latest) = (self.who.clone(), self.latest.clone());
                crate::rt::spawn(async move {
                    tokio::time::sleep(SIGN_IN_HOLD).await;
                    if latest.load(Ordering::SeqCst) == n {
                        apply(&who, &r, true);
                    }
                });
            } else {
                apply(&self.who, &r, true);
            }
        }
    }
}

/// `news`: tell the user (notifications).
fn apply(who: &Who, r: &Report, news: bool) {
    // (closed meanwhile: it has no status any more)
    if super::pty::info(&who.id).is_err() {
        return;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let Some((status, change)) = crate::notify::hooks::report(&who.id, &who.cwd, "Antigravity", r, now) else { return };
    crate::notify::emit("agent-status", serde_json::to_value(&status).unwrap_or_default());
    if news {
        crate::rt::spawn(async move { crate::notify::on_change(&status, change).await });
    }
}
