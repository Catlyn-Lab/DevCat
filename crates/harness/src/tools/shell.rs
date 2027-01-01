//! Run a command: PowerShell on Windows, bash (or sh) elsewhere. Each call is a fresh process in
//! the project folder; output is stdout and stderr together, then the exit code.
use super::live::{Decoder, Live};
use super::{Tool, ToolCtx, ToolOutput, str_arg};
use crate::approval::Kind;
use crate::message::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// Bytes kept of the start and of the end of each of a command's streams. The model gets far less
/// ([`super::MAX_OUTPUT`]); the rest is for the saved copy of a long output.
const KEEP: usize = 1024 * 1024;

/// How long the command may run: `timeout_secs`, at most [`MAX_TIMEOUT`]. Models often write
/// `timeout` instead (other agents' shell tools call it that, some in milliseconds); ignoring it
/// stops a build the model gave five minutes after two.
pub fn limit_of(input: &Value) -> Duration {
    let secs = input.get("timeout_secs").and_then(Value::as_u64).or_else(|| {
        // nobody means more than an hour: that's milliseconds
        input.get("timeout").and_then(Value::as_u64).map(|t| if t > 3_600 { t / 1_000 } else { t })
    });
    secs.filter(|s| *s > 0).map(Duration::from_secs).unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT)
}

pub struct Shell;

fn shell_name() -> &'static str {
    if cfg!(windows) { "PowerShell" } else { "bash" }
}

#[async_trait]
impl Tool for Shell {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "shell".into(),
            description: format!(
                "Run a {} command in the project folder and return its output and exit code. Each call is a new process (`cd` doesn't carry over). Not interactive: don't start editors, pagers or servers that never exit. Default timeout 120 s, at most 600 s.",
                shell_name()
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "description": { "type": "string", "description": "What the command does and what for, in a few plain words" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 600 }
                },
                "required": ["command"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Exec
    }
    fn summary(&self, input: &Value) -> String {
        input.get("command").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    fn timeout(&self, input: &Value) -> Duration {
        // the pipeline's limit; a little over the command's own, so its message wins
        limit_of(input) + Duration::from_secs(5)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let command = match str_arg(&input, "command") {
            Ok(c) => c,
            Err(e) => return e,
        };
        let limit = limit_of(&input);
        // the sandbox's guard lives until the command has started
        let (cmd, _guard) = match command_for(command, ctx) {
            Ok(c) => c,
            Err(e) => return ToolOutput::err(format!("Not run: the sandbox is on and couldn't be used. {e}")),
        };
        let (text, code) = match run_process(cmd, ctx, limit, shell_name()).await {
            Ok(r) => r,
            Err(e) => return e,
        };
        match code {
            // 0xC0000142 / 0xC0000017: Windows couldn't start the process (out of memory
            // or desktop heap). The command itself was never run.
            Some(c @ (-1073741502 | -1073741801)) if text.is_empty() => ToolOutput::err(format!(
                "{} didn't start (exit code {c:#X}): Windows is low on memory. The command was not run; try it again, or ask the user to free some memory.",
                shell_name()
            )),
            _ => exit_output(text, code),
        }
    }
}

/// A stream's output, cut as it's read: its first and last [`KEEP`] bytes, so a command that prints
/// gigabytes doesn't take them in memory.
#[derive(Default)]
pub struct Capped {
    head: Vec<u8>,
    /// At most twice [`KEEP`] between two cuts.
    tail: Vec<u8>,
    dropped: u64,
}

impl Capped {
    pub fn push(&mut self, mut bytes: &[u8]) {
        let room = KEEP - self.head.len();
        if room > 0 {
            let (first, rest) = bytes.split_at(room.min(bytes.len()));
            self.head.extend_from_slice(first);
            bytes = rest;
        }
        self.tail.extend_from_slice(bytes);
        if self.tail.len() > 2 * KEEP {
            self.trim();
        }
    }

    fn trim(&mut self) {
        let over = self.tail.len().saturating_sub(KEEP);
        self.tail.drain(..over);
        self.dropped += over as u64;
    }

    /// Read `from` to its end, and say it to `live` as it comes. What came before a stop is in here
    /// already.
    pub async fn fill(&mut self, mut from: impl AsyncRead + Unpin, live: &Live) {
        let mut buf = vec![0; 64 * 1024];
        let mut decoder = Decoder::default();
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            self.push(&buf[..n]);
            live.say(&decoder.text(&buf[..n]));
        }
    }

    pub fn text(mut self) -> String {
        self.trim();
        if self.dropped == 0 {
            self.head.append(&mut self.tail);
            return String::from_utf8_lossy(&self.head).into_owned();
        }
        // a character cut in two isn't shown as a broken one
        let head = match std::str::from_utf8(&self.head) {
            Err(e) if e.error_len().is_none() => &self.head[..e.valid_up_to()],
            _ => &self.head[..],
        };
        let skip = self.tail.iter().take(3).take_while(|b| **b & 0xC0 == 0x80).count();
        format!("{}\n\n[… {} bytes of output not kept …]\n\n{}", String::from_utf8_lossy(head), self.dropped, String::from_utf8_lossy(&self.tail[skip..]))
    }
}

/// stdout, then stderr when it says something.
fn joined(out: Capped, err: Capped) -> String {
    let (mut text, err) = (out.text(), err.text());
    if !err.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err);
    }
    text.trim_end().to_string()
}

/// Run `cmd` in the project folder with no stdin: stdout and stderr together (at most [`KEEP`] from
/// the start and end of each; the pipeline cuts what the model gets), and the exit code. One that
/// takes too long is an error with what it printed until then. `what` names the program in errors.
pub(super) async fn run_process(mut cmd: tokio::process::Command, ctx: &ToolCtx, limit: Duration, what: &str) -> Result<(String, Option<i32>), ToolOutput> {
    cmd.current_dir(&ctx.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    own_group(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| ToolOutput::err(format!("Couldn't start {what}: {e}")))?;
    // On a timeout or a stop (this future is dropped), what the command started goes with it.
    // Killing only the shell would leave a build or an install running: it keeps its locks, and
    // the next command waits on them until it times out too.
    let tree = crate::hooks::Tree::of(&child);
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (mut out, mut err) = (Capped::default(), Capped::default());
    let read = async {
        tokio::join!(out.fill(stdout, &ctx.live), err.fill(stderr, &ctx.live));
        child.wait().await
    };
    let Ok(status) = tokio::time::timeout(limit, read).await else {
        let text = joined(out, err);
        return Err(ToolOutput::err(format!("{text}\nTimed out after {} s and was stopped, with everything it started.", limit.as_secs()).trim_start().to_string()));
    };
    // it ended by itself: what it left running on purpose stays
    tree.done();
    Ok((joined(out, err), status.ok().and_then(|s| s.code())))
}

/// Its own session: no terminal to take over (see #2), and the whole group can be killed.
fn own_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    // SAFETY: only an async-signal-safe call between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            libc_setsid();
            Ok(())
        });
    }
    // DevCat has no console of its own: without this, Windows opens one per command and it flashes
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

/// Starts a chat's background commands on this computer (`crate::jobs`), as [`Shell`] would.
pub struct Local;

#[async_trait]
impl crate::jobs::Starter for Local {
    async fn start(&self, command: &str, ctx: &ToolCtx) -> Result<crate::jobs::Started, ToolOutput> {
        let (mut cmd, guard) = command_for(command, ctx).map_err(|e| ToolOutput::err(format!("Not run: the sandbox is on and couldn't be used. {e}")))?;
        cmd.current_dir(&ctx.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        own_group(&mut cmd);
        let child = cmd.spawn().map_err(|e| ToolOutput::err(format!("Couldn't start {}: {e}", shell_name())))?;
        Ok(crate::jobs::Started { child, group: true, mark: None, keep: Box::new(guard) })
    }
}

/// The output of a finished process for the model: an error unless it exited with 0.
pub fn exit_output(text: String, code: Option<i32>) -> ToolOutput {
    match code {
        Some(0) => ToolOutput::ok(if text.is_empty() { "(no output)".into() } else { text }),
        Some(c) => ToolOutput::err(format!("{text}\n(exit code {c})").trim_start().to_string()),
        None => ToolOutput::err(format!("{text}\n(killed by a signal)").trim_start().to_string()),
    }
}

fn command_for(command: &str, ctx: &ToolCtx) -> Result<(tokio::process::Command, crate::sandbox::Guard), String> {
    if cfg!(windows) {
        // UTF-8 output instead of the console code page
        let script = format!("[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $ProgressPreference = 'SilentlyContinue'; {command}");
        let args = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script].map(String::from);
        crate::sandbox::command("powershell.exe", &args, &ctx.cwd, ctx.sandbox, true)
    } else {
        let sh = if std::path::Path::new("/bin/bash").exists() { "/bin/bash" } else { "/bin/sh" };
        // the repository is git's: no hooks or config planted for a later git call
        crate::sandbox::command(sh, &["-c".to_string(), command.to_string()], &ctx.cwd, ctx.sandbox, true)
    }
}

#[cfg(unix)]
pub(crate) fn libc_setsid() {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    // SAFETY: async-signal-safe; can't fail in a freshly forked child.
    unsafe {
        setsid();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_reports_exit_code_and_times_out() {
        let ctx = ToolCtx::at(std::env::temp_dir());
        let ok = Shell.run(json!({ "command": "echo hello" }), &ctx).await;
        assert_eq!((ok.content.trim(), ok.is_error), ("hello", false));

        let fail = Shell.run(json!({ "command": if cfg!(windows) { "Write-Error 'boom'; exit 3" } else { "echo boom >&2; exit 3" } }), &ctx).await;
        assert!(fail.is_error && fail.content.contains("boom") && fail.content.contains("exit code 3"), "{}", fail.content);

        let slow = Shell.run(json!({ "command": if cfg!(windows) { "Start-Sleep -Seconds 5" } else { "sleep 5" }, "timeout_secs": 1 }), &ctx).await;
        assert!(slow.is_error && slow.content.contains("Timed out"), "{}", slow.content);
    }

    #[test]
    fn the_time_limit_is_read_however_the_model_writes_it() {
        let secs = |input: Value| limit_of(&input).as_secs();
        assert_eq!(secs(json!({ "command": "x" })), 120);
        assert_eq!(secs(json!({ "command": "x", "timeout_secs": 300 })), 300);
        // `timeout`, in seconds or (as some agents' tools have it) milliseconds
        assert_eq!(secs(json!({ "command": "x", "timeout": 300 })), 300);
        assert_eq!(secs(json!({ "command": "x", "timeout": 300_000 })), 300);
        assert_eq!(secs(json!({ "command": "x", "timeout_secs": 30, "timeout": 300 })), 30);
        // never more than ten minutes, and nonsense is the default
        assert_eq!(secs(json!({ "command": "x", "timeout_secs": 9_000 })), 600);
        assert_eq!(secs(json!({ "command": "x", "timeout": 0 })), 120);
        assert_eq!(secs(json!({ "command": "x", "timeout": "soon" })), 120);
    }

    #[tokio::test]
    async fn a_timeout_keeps_what_the_command_printed() {
        let ctx = ToolCtx::at(std::env::temp_dir());
        // (PowerShell itself takes a second or more to start)
        let (command, secs) = if cfg!(windows) { ("'test one ok'; [Console]::Error.WriteLine('a warning'); Start-Sleep -Seconds 60", 10) } else { ("echo 'test one ok'; echo 'a warning' >&2; sleep 60", 2) };
        let slow = Shell.run(json!({ "command": command, "timeout_secs": secs }), &ctx).await;
        assert!(slow.is_error, "{}", slow.content);
        assert!(slow.content.starts_with("test one ok") && slow.content.contains("a warning"), "{}", slow.content);
        assert!(slow.content.ends_with(&format!("Timed out after {secs} s and was stopped, with everything it started.")), "{}", slow.content);
    }

    #[test]
    fn output_is_cut_as_it_is_read() {
        // little output: all of it, whatever the pieces
        let mut c = Capped::default();
        "a small é output".as_bytes().iter().for_each(|b| c.push(&[*b]));
        assert_eq!(c.text(), "a small é output");
        // up to the start and the end that are kept, nothing is lost
        let mut c = Capped::default();
        c.push(&vec![b'x'; 2 * KEEP]);
        assert_eq!(c.text(), "x".repeat(2 * KEEP));

        // 50 MB: never more than the start and twice the end in memory
        let mut c = Capped::default();
        c.push(b"START");
        let chunk = "é".repeat(32 * 1024);
        for _ in 0..800 {
            c.push(chunk.as_bytes());
            assert!(c.head.len() + c.tail.len() <= 3 * KEEP + chunk.len());
        }
        c.push(b"END");
        let text = c.text();
        assert!(text.starts_with("STARTé") && text.ends_with("éEND") && text.contains("bytes of output not kept"));
        assert!(text.len() < 2 * KEEP + 200, "{}", text.len());
        // both cuts fall inside an é here: neither shows as a broken character
        assert!(!text.contains('\u{FFFD}'));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_that_prints_too_much_keeps_its_start_end_and_exit_code() {
        let ctx = ToolCtx::at(std::env::temp_dir());
        let big = Shell.run(json!({ "command": "echo first; yes | head -c 20000000; echo last; exit 3" }), &ctx).await;
        assert!(big.is_error && big.content.starts_with("first\n") && big.content.ends_with("last\n(exit code 3)"));
        assert!(big.content.len() < 2 * KEEP + 200, "{}", big.content.len());
    }

    /// A command that times out takes what it started with it: a build left running would keep
    /// its locks and make the next command wait.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_stops_what_the_command_started_too() {
        let dir = std::env::temp_dir().join(format!("devcat-harness-shell-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = ToolCtx::at(&dir);
        // a child of the shell that would write a file after the timeout, if it were still alive
        let slow = Shell.run(json!({ "command": "(sleep 3; echo late > late.txt) & wait", "timeout_secs": 1 }), &ctx).await;
        assert!(slow.is_error && slow.content.contains("Timed out"), "{}", slow.content);
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(!dir.join("late.txt").exists(), "the command's child outlived the timeout");

        // a command that ends by itself leaves what it started in the background alone
        let ok = Shell.run(json!({ "command": "(sleep 1; echo kept > kept.txt) > /dev/null 2>&1 &" }), &ctx).await;
        assert!(!ok.is_error, "{}", ok.content);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(dir.join("kept.txt").exists(), "a background process was killed with a command that ended normally");
        let _ = std::fs::remove_dir_all(dir);
    }
}
