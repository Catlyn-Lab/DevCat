//! The status of a terminal's agent CLI that writes it into its output (Codex and Antigravity,
//! `notify::osc`), as the status and notifications Claude Code's hooks give. A terminal in the terminal
//! host (`host/`) is followed by the DevCat attached to it, which tells the user. The host follows it too
//! and only keeps the status, as it keeps the hooks': a DevCat that attaches later reads the kept output
//! only, and what said the turn works may not be in it any more.
use super::pty::PtyInfo;
use crate::notify::osc::{Records, Report, Scanner, State};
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
    /// The `app=` it writes, and what DevCat calls it.
    app: &'static str,
    name: &'static str,
    scanner: Scanner,
    records: Records,
    /// Counts the reports: one held back is dropped when another came.
    latest: Arc<AtomicU64>,
}

/// Does this terminal's program report its status this way? Only on this computer: DevCat asks for it
/// there (`pty::open`), and a host's output isn't believed.
fn reports(info: &PtyInfo) -> Option<(&'static str, &'static str)> {
    let agent = match info.agent_kind.as_deref()? {
        "antigravity" => ("antigravity", "Antigravity"),
        "codex" => ("codex", "Codex"),
        _ => return None,
    };
    super::remote::Target::parse(&info.cwd).is_none().then_some(agent)
}

impl Reports {
    pub(super) fn for_terminal(info: &PtyInfo) -> Option<Reports> {
        let (app, name) = reports(info)?;
        Some(Reports { who: Who { id: info.id.clone(), cwd: info.cwd.clone() }, app, name, scanner: Scanner::default(), records: Records::default(), latest: Default::default() })
    }

    /// The output of a terminal taken over (the terminal host): where it is now, without news.
    pub(super) fn restore(&mut self, shown: &[u8]) {
        let found = self.scanner.feed(shown, self.app);
        if let Some(r) = found.into_iter().map(|r| self.records.apply(r)).last() {
            apply(&self.who.id, &self.who.cwd, self.name, &r, false);
        }
    }

    pub(super) fn feed(&mut self, output: &[u8]) {
        // (the host tells nobody)
        let news = !super::host::is_host();
        for r in self.scanner.feed(output, self.app) {
            let r = self.records.apply(r);
            let n = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
            if r.state == State::Blocked && r.kind.as_deref() == Some("auth") {
                let (who, name, latest) = (self.who.clone(), self.name, self.latest.clone());
                crate::rt::spawn(async move {
                    tokio::time::sleep(SIGN_IN_HOLD).await;
                    if latest.load(Ordering::SeqCst) == n {
                        apply(&who.id, &who.cwd, name, &r, news);
                    }
                });
            } else {
                apply(&self.who.id, &self.who.cwd, self.name, &r, news);
            }
        }
    }
}

/// A status of the terminal `id`'s agent. `news`: tell the user (notifications).
pub(crate) fn apply(id: &str, cwd: &str, name: &str, r: &Report, news: bool) {
    // (closed meanwhile: it has no status any more)
    if super::pty::info(id).is_err() {
        return;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let Some((status, change)) = crate::notify::hooks::report(id, cwd, name, r, now) else { return };
    crate::notify::emit("agent-status", serde_json::to_value(&status).unwrap_or_default());
    if news {
        crate::rt::spawn(async move { crate::notify::on_change(&status, change).await });
    }
}
