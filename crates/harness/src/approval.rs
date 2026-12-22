//! Who may run what. Each tool call has a [`Kind`]; the session's [`Policy`] says which kinds
//! need a yes from the user, and an [`Approver`] (the chat UI, the phone) gives it. Anything that
//! goes wrong while asking counts as a no.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Policy {
    /// Edits and commands need approval.
    #[default]
    Ask,
    /// Edits inside the project run without asking; commands and outside edits still ask.
    AutoEdit,
    /// Nothing asks.
    Bypass,
    /// Look around and propose a plan: reading runs, web pages and queries ask, and nothing that
    /// changes something (edits, commands) runs at all until the user starts the plan.
    Plan,
}

/// What a tool call does, for approval purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Reads files or searches. Never asks.
    Read,
    /// Changes a file inside the project.
    Edit,
    /// Changes a file outside the project.
    EditOutside,
    /// Runs a command.
    Exec,
    /// Reads a URL. Asks like a command: the URL itself can carry data out of the project.
    Fetch,
    /// Reads data from one of the user's connections (database rows, Redis keys, cluster objects,
    /// logs). Asks in `Ask` only: the data goes to the model's provider.
    Query,
}

impl Policy {
    pub fn needs_approval(self, kind: Kind) -> bool {
        !matches!((self, kind), (_, Kind::Read) | (Policy::Bypass, _) | (Policy::AutoEdit, Kind::Edit | Kind::Query))
    }

    /// How much runs without asking: the lower, the stricter.
    fn freedom(self) -> u8 {
        match self {
            Policy::Plan => 0,
            Policy::Ask => 1,
            Policy::AutoEdit => 2,
            Policy::Bypass => 3,
        }
    }

    /// Calls this policy doesn't run at all, not even with a yes: in plan mode, anything that
    /// changes something.
    pub fn refuses(self, kind: Kind) -> bool {
        self == Policy::Plan && matches!(kind, Kind::Edit | Kind::EditOutside | Kind::Exec)
    }
}

/// The policy, and whether someone away from the computer chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    pub policy: Policy,
    /// It was set, or the turn was last spoken to, from a phone or a chat app: such a mode answers
    /// for no call that needs a yes at the computer ([`crate::tools::Tool::at_computer`]).
    pub away: bool,
}

impl From<Policy> for Mode {
    fn from(policy: Policy) -> Mode {
        Mode { policy, away: false }
    }
}

impl Mode {
    pub fn away(policy: Policy) -> Mode {
        Mode { policy, away: true }
    }
    /// The policy for one call: a call for the computer asks there whatever was chosen elsewhere.
    pub fn for_call(self, at_computer: bool) -> Policy {
        match self.policy {
            Policy::AutoEdit | Policy::Bypass if self.away && at_computer => Policy::Ask,
            p => p,
        }
    }
}

/// The policy a running agent goes by. Shared: the app keeps a clone, so a mode the user switches to
/// while the agent works counts from its next tool call on, not from the next message. Whoever waits
/// for the user hears of the switch too ([`LivePolicy::until`]).
#[derive(Debug, Clone)]
pub struct LivePolicy(Arc<watch::Sender<Mode>>);

impl Default for LivePolicy {
    fn default() -> Self {
        LivePolicy::new(Policy::default())
    }
}

impl LivePolicy {
    pub fn new(policy: Policy) -> LivePolicy {
        LivePolicy(Arc::new(watch::channel(policy.into()).0))
    }
    pub fn get(&self) -> Policy {
        self.mode().policy
    }
    pub fn mode(&self) -> Mode {
        *self.0.borrow()
    }
    pub fn set(&self, mode: impl Into<Mode>) {
        self.0.send_replace(mode.into());
    }
    /// Switch to `policy` only if it allows less than the one now: what a message sent while the
    /// agent works may do (it can come from a phone or a chat app, with that place's own mode).
    /// True when it switched. One from away counts as [`Mode::away`] either way: from here on the
    /// turn does what it said.
    pub fn tighten(&self, mode: impl Into<Mode>) -> bool {
        let mode = mode.into();
        let mut stricter = false;
        self.0.send_if_modified(|now| {
            let before = *now;
            stricter = mode.policy.freedom() < now.policy.freedom();
            if stricter {
                *now = mode;
            }
            now.away |= mode.away;
            *now != before
        });
        stricter
    }
    /// Wait until the mode is one `is` says yes to, and return it (at once when it already is).
    pub(crate) async fn until(&self, is: impl Fn(Mode) -> bool + Send) -> Mode {
        let mut rx = self.0.subscribe();
        // (the sender lives as long as `self`, so waiting can't fail)
        rx.wait_for(|p| is(*p)).await.map(|p| *p).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub tool_use_id: String,
    pub tool: String,
    pub kind: Kind,
    /// One line for the prompt: the command, or the file being changed.
    pub summary: String,
    pub input: Value,
    /// What the user must type to allow it (see `Tool::confirm`); a plain allow doesn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Why this call asks whatever the policy (a command that, say, deletes a system folder: see
    /// [`crate::danger::floor`]). Such a call is allowed once at a time, never for the session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// The permission rules "always allow" adds for this command ([`crate::rules::suggest`]). None:
    /// a call it isn't offered for (when it's a command), or one allowed by its tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub always: Option<Always>,
    /// Why a permission rule makes this call ask, whatever the policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Always {
    pub rules: Vec<String>,
    /// They can be kept for the project ([`Decision::AllowRule`]), not only for the chat.
    pub saves: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "kebab-case")]
pub enum Decision {
    Allow,
    /// Allow this tool for the rest of the session without asking again; for a command, only what
    /// `ApprovalRequest::always` names.
    AllowForSession,
    /// Allow it, and what `ApprovalRequest::always` names from now on in this project. (The rules are
    /// the harness's own: whoever answers can't choose others.)
    AllowRule,
    Deny { reason: Option<String> },
    /// Allow a call that names what to type (`ApprovalRequest::confirm`), with what the user typed.
    /// For any other call it's a plain allow.
    Confirm { text: String },
}

impl Decision {
    /// Whether this answer lets the call run: for one that needs `confirm` typed, only that text.
    pub fn allows(&self, confirm: Option<&str>) -> bool {
        match (self, confirm) {
            (Decision::Deny { .. }, _) => false,
            (Decision::Confirm { text }, Some(want)) => text.trim() == want,
            (_, Some(_)) => false,
            _ => true,
        }
    }
}

/// A question the model asks the user (the `ask_user` tool).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub tool_use_id: String,
    pub question: String,
    /// Suggested answers to pick from; the user can always type their own.
    pub options: Vec<String>,
}

/// The plan the model puts to the user (the `plan_ready` tool, plan mode only).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRequest {
    pub tool_use_id: String,
    /// The plan, in Markdown.
    pub plan: String,
}

/// What the user says to a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "kebab-case")]
pub enum PlanAnswer {
    /// Start on it, in this mode from now on (`ask` or `auto-edit`).
    Start { policy: Policy },
    /// Not yet: go on planning, with what to change.
    Keep { comment: Option<String> },
}

#[async_trait]
pub trait Approver: Send + Sync {
    /// Ask the user. `by` in the returned pair names who answered (for the audit log).
    async fn decide(&self, req: &ApprovalRequest) -> (Decision, String);
    /// Put a question to the user and wait for the answer (None = nobody can answer).
    async fn ask(&self, _q: &Question) -> Option<String> {
        None
    }
    /// Whether this chat may keep permission rules for its project.
    fn saves_rules(&self) -> bool {
        false
    }
    /// Keep `rules` (allow) for the project; they count from here on.
    async fn save_rules(&self, _rules: &[String]) -> Result<(), String> {
        Err("rules can't be saved here".into())
    }
    /// Whether someone is there to look at a plan ([`Approver::plan`]): only then does the model
    /// get the `plan_ready` tool; without it, it answers with the plan.
    fn takes_plans(&self) -> bool {
        false
    }
    /// Show the user a plan and wait for what they say (None = nobody can answer).
    async fn plan(&self, _p: &PlanRequest) -> Option<PlanAnswer> {
        None
    }
}

/// Refuses everything: the default when nobody can answer (fail closed).
pub struct DenyAll;

#[async_trait]
impl Approver for DenyAll {
    async fn decide(&self, _: &ApprovalRequest) -> (Decision, String) {
        (Decision::Deny { reason: Some("No one is available to approve this.".into()) }, "policy".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queued_message_only_makes_the_policy_stricter() {
        let p = LivePolicy::new(Policy::AutoEdit);
        p.clone().tighten(Policy::Bypass);
        assert_eq!(p.get(), Policy::AutoEdit);
        p.clone().tighten(Policy::Ask);
        assert_eq!(p.get(), Policy::Ask);
        p.clone().tighten(Policy::Plan);
        assert_eq!(p.get(), Policy::Plan);
        p.clone().tighten(Policy::Ask);
        assert_eq!(p.get(), Policy::Plan);
        // the user's own switch goes both ways
        p.clone().set(Policy::Bypass);
        assert_eq!(p.get(), Policy::Bypass);
    }

    #[test]
    fn a_mode_from_away_answers_for_no_call_at_the_computer() {
        for p in [Policy::Ask, Policy::AutoEdit, Policy::Bypass, Policy::Plan] {
            assert_eq!((Mode::from(p).for_call(true), Mode::away(p).for_call(false)), (p, p));
            assert!(Mode::away(p).for_call(true).needs_approval(Kind::Exec) && Mode::away(p).for_call(true).needs_approval(Kind::Query));
        }
        assert!(Mode::away(Policy::Plan).for_call(true).refuses(Kind::Exec));
        // a message from a phone into a turn the computer let run free
        let p = LivePolicy::new(Policy::Bypass);
        assert!(!p.tighten(Mode::away(Policy::Bypass)));
        assert_eq!(p.mode(), Mode::away(Policy::Bypass));
        // the computer's own message brings no freer mode, its switch does
        assert!(!p.tighten(Policy::Bypass) && p.mode().away);
        p.set(Policy::Bypass);
        assert_eq!(p.mode(), Policy::Bypass.into());
    }

    #[test]
    fn policy_table() {
        use Kind::*;
        let row = |p: Policy| [Read, Edit, EditOutside, Exec, Fetch, Query].map(|k| p.needs_approval(k));
        assert_eq!(row(Policy::Ask), [false, true, true, true, true, true]);
        assert_eq!(row(Policy::AutoEdit), [false, false, true, true, true, false]);
        assert_eq!(row(Policy::Bypass), [false, false, false, false, false, false]);
        // plan mode: reading runs, web pages and queries ask, and changes never run
        assert_eq!(row(Policy::Plan), [false, true, true, true, true, true]);
        assert_eq!([Read, Edit, EditOutside, Exec, Fetch, Query].map(|k| Policy::Plan.refuses(k)), [false, true, true, true, false, false]);
        assert!(![Read, Edit, EditOutside, Exec, Fetch, Query].iter().any(|&k| Policy::Ask.refuses(k)));
    }
}
