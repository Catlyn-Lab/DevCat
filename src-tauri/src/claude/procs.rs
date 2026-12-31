//! Ending everything a terminal started: a closed tab mustn't leave its program's helpers running
//! (Claude Code's MCP servers, a dev server started from the shell, a build).
//!
//! On macOS and Linux a terminal's program leads its own session (portable-pty calls `setsid`), and
//! what it starts stays in that session unless it leaves on purpose. So a terminal's processes are
//! the ones in its session, plus what those started while they're still their parent. A daemon
//! that left the session and lost its parent is neither and keeps running: ssh's shared master
//! connection (`ControlPersist`, `remote::ssh_args`), which other tabs and file commands use, or a
//! tmux server.
//!
//! On Windows the program's process tree is ended with `taskkill /T` while the program still runs;
//! what outlives it there isn't found.
#[cfg(unix)]
use std::time::{Duration, Instant};

/// A process seen in a terminal's session. Its session is checked again before every signal, so a
/// pid given to another process meanwhile is left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pid: i32,
    #[cfg(unix)]
    sid: i32,
}

/// Every process: (pid, parent pid).
#[cfg(unix)]
fn table() -> Vec<(i32, i32)> {
    let Ok(out) = std::process::Command::new("/bin/ps").args(["-A", "-o", "pid=,ppid="]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else {
        return vec![];
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace().map(str::parse::<i32>);
            Some((f.next()?.ok()?, f.next()?.ok()?))
        })
        .collect()
}

#[cfg(unix)]
fn sid_of(pid: i32) -> i32 {
    // SAFETY: a plain system call; -1 when the process is gone.
    unsafe { libc::getsid(pid) }
}

/// The processes of the session `leader` leads (its own pid while it runs), and what they started.
/// Never DevCat itself.
#[cfg(unix)]
pub fn of_session(leader: u32) -> Vec<Proc> {
    in_session(leader, &table())
}

#[cfg(unix)]
fn in_session(leader: u32, rows: &[(i32, i32)]) -> Vec<Proc> {
    let leader = leader as i32;
    if leader <= 1 {
        return vec![];
    }
    let me = std::process::id() as i32;
    members(leader, me, rows, sid_of)
        .into_iter()
        .filter_map(|pid| {
            let sid = sid_of(pid);
            (sid > 0).then_some(Proc { pid, sid })
        })
        .collect()
}

/// The processes of the group `leader` leads, and what they started, also in a session of its own. Never
/// DevCat itself.
#[cfg(unix)]
pub fn of_group(leader: u32) -> Vec<Proc> {
    let Some(leader) = i32::try_from(leader).ok().filter(|l| *l > 1) else { return vec![] };
    // SAFETY: a plain system call; -1 when the process is gone.
    let found = members(leader, std::process::id() as i32, &table(), |p| unsafe { libc::getpgid(p) });
    found.into_iter().map(|pid| Proc { pid, sid: sid_of(pid) }).filter(|p| p.sid > 0).collect()
}

/// End the group `leader` leads and what it started, also in a group of its own: an agent runs its
/// commands that way, and ending only the agent leaves them running.
pub async fn end_group(leader: u32) {
    let _ = tokio::task::spawn_blocking(move || {
        #[cfg(unix)]
        end(&of_group(leader), Duration::from_secs(2));
        #[cfg(windows)]
        kill_tree(leader);
    })
    .await;
}

/// The process ids of each leader's terminal, in the same order (one look at the process table).
#[cfg(unix)]
pub fn of_sessions(leaders: &[u32]) -> Vec<Vec<u32>> {
    let rows = table();
    leaders.iter().map(|l| in_session(*l, &rows).into_iter().map(|p| p.pid as u32).collect()).collect()
}

/// What a process holds (its share of memory and swap; macOS: what Activity Monitor shows) in bytes,
/// and when it started (only to tell it from a later process with its pid). None: it's gone.
#[cfg(target_os = "macos")]
pub fn memory(pid: u32) -> Option<(u64, u64)> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: flavor 2 (RUSAGE_INFO_V2) fills a `rusage_info_v2`, which is plain numbers.
    let info = unsafe { (libc::proc_pid_rusage(pid as i32, 2, info.as_mut_ptr().cast()) == 0).then(|| info.assume_init())? };
    Some((info.ri_phys_footprint, info.ri_proc_start_abstime))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn memory(pid: u32) -> Option<(u64, u64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb = |k: &str| status.lines().find_map(|l| l.strip_prefix(k)?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // field 22 (starttime), counted after the name, which may hold spaces and brackets
    let started = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
    Some(((kb("RssAnon:") + kb("VmSwap:")) * 1024, started))
}

/// The files a process of this user has open, to find the log an agent CLI writes to
/// (`ai::antigravity_chat`). Empty when they can't be read (and always on Windows).
#[cfg(target_os = "macos")]
pub fn open_files(pid: u32) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    // `vnode_fdinfowithpath` of <sys/proc_info.h>, which libc doesn't have: a `proc_fileinfo` (24
    // bytes), then the vnode and its path
    #[repr(C)]
    struct FdPath {
        file: [u64; 3],
        vnode: libc::vnode_info_path,
    }
    const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;
    let Ok(pid) = i32::try_from(pid) else { return vec![] };
    let one = size_of::<libc::proc_fdinfo>();
    // SAFETY: without a buffer, the call only says how many bytes the list needs.
    let need = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return vec![];
    }
    // room for a few opened meanwhile
    let mut fds = vec![libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }; (need as usize / one + 8).min(4096)];
    // SAFETY: the buffer holds as many bytes as the call is told it does.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), (fds.len() * one) as libc::c_int) };
    fds.truncate((got.max(0) as usize) / one);
    let mut out = vec![];
    for fd in fds.iter().filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32) {
        let mut info = std::mem::MaybeUninit::<FdPath>::zeroed();
        let size = size_of::<FdPath>() as libc::c_int;
        // SAFETY: the flavor fills a `vnode_fdinfowithpath`, which `FdPath` lays out, plain numbers.
        if unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, info.as_mut_ptr().cast(), size) } != size {
            continue;
        }
        // SAFETY: all of it was written (and it started zeroed).
        let info = unsafe { info.assume_init() };
        let path: Vec<u8> = info.vnode.vip_path.iter().flatten().map(|c| *c as u8).take_while(|b| *b != 0).collect();
        if !path.is_empty() {
            out.push(std::ffi::OsString::from_vec(path).into());
        }
    }
    out
}

#[cfg(target_os = "linux")]
pub fn open_files(pid: u32) -> Vec<std::path::PathBuf> {
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return vec![] };
    fds.flatten().filter_map(|f| std::fs::read_link(f.path()).ok()).filter(|p| p.is_absolute()).collect()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn open_files(_pid: u32) -> Vec<std::path::PathBuf> {
    vec![]
}

/// A process's name, without its folder.
#[cfg(unix)]
pub fn name(pid: u32) -> Option<String> {
    let out = std::process::Command::new("/bin/ps").args(["-o", "comm=", "-p", &pid.to_string()]).stdin(std::process::Stdio::null()).output().ok()?;
    let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
    full.rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_string)
}

/// End one process (`end`).
#[cfg(unix)]
pub fn end_one(pid: u32) {
    let pid = pid as i32;
    let sid = sid_of(pid);
    if pid > 1 && sid > 0 {
        end(&[Proc { pid, sid }], Duration::from_secs(2));
    }
}

/// Windows: the committed memory of a process (what the system runs out of) and its creation time.
#[cfg(windows)]
pub fn memory(pid: u32) -> Option<(u64, u64)> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [exited, kernel, user] = &mut other;
    // SAFETY: the handle is ours until it's closed below, and every pointer is to a local of the right size.
    let ok = unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let ok = GetProcessMemoryInfo(h, &mut mem, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() && GetProcessTimes(h, &mut created, exited, kernel, user).is_ok();
        let _ = CloseHandle(h);
        ok
    };
    ok.then(|| (mem.PagefileUsage as u64, (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)))
}

/// Windows: every process as (pid, parent pid, name).
#[cfg(windows)]
fn table() -> Vec<(u32, u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut out = vec![];
    // SAFETY: the snapshot handle is ours until it's closed below; `e` says its size, as asked.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// `leader` and what it started, directly or not. Windows keeps the pid of a parent that is gone, and
/// may give it to a new process: a child is never older than its parent.
#[cfg(any(windows, test))]
fn tree(leader: u32, me: u32, rows: &[(u32, u32)], started: impl Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut found = vec![];
    let mut todo: Vec<(u32, u64)> = started(leader).filter(|_| leader > 4 && leader != me).map(|s| (leader, s)).into_iter().collect();
    while let Some((pid, since)) = todo.pop() {
        found.push(pid);
        let kids = rows.iter().filter(|(p, pp)| *pp == pid && *p != me && *p != pid).map(|r| r.0);
        for k in kids {
            if !found.contains(&k) && !todo.iter().any(|t| t.0 == k) {
                todo.extend(started(k).filter(|s| *s >= since).map(|s| (k, s)));
            }
        }
    }
    found
}

#[cfg(windows)]
pub fn of_sessions(leaders: &[u32]) -> Vec<Vec<u32>> {
    let rows: Vec<(u32, u32)> = table().into_iter().map(|r| (r.0, r.1)).collect();
    leaders.iter().map(|l| tree(*l, std::process::id(), &rows, |p| memory(p).map(|m| m.1))).collect()
}

#[cfg(windows)]
pub fn name(pid: u32) -> Option<String> {
    table().into_iter().find(|r| r.0 == pid).map(|r| r.2)
}

/// End one process and what it started, as `tree` finds it. Not `taskkill /T`: that also ends a process
/// that only has the pid of a gone parent.
#[cfg(windows)]
pub fn end_one(pid: u32) {
    let rows: Vec<(u32, u32)> = table().into_iter().map(|r| (r.0, r.1)).collect();
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    let found = tree(pid, std::process::id(), &rows, |p| {
        let s = memory(p).map(|m| m.1);
        seen.borrow_mut().extend(s.map(|s| (p, s)));
        s
    });
    let seen = seen.into_inner();
    // parents first, so they start nothing new
    for p in found {
        terminate(p, seen[&p]);
    }
}

/// End `pid` if it's still the process created at `started`.
#[cfg(windows)]
fn terminate(pid: u32, started: u64) {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [exited, kernel, user] = &mut other;
    // SAFETY: the handle is ours until it's closed below (and keeps the pid from being given away
    // meanwhile); every pointer is to a local.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return };
        if GetProcessTimes(h, &mut created, exited, kernel, user).is_ok() && (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime) == started {
            let _ = TerminateProcess(h, 1);
        }
        let _ = CloseHandle(h);
    }
}

/// `of_session` over a process table, with `sid` telling each process's session.
#[cfg(unix)]
fn members(leader: i32, me: i32, rows: &[(i32, i32)], sid: impl Fn(i32) -> i32) -> Vec<i32> {
    let mut found: Vec<i32> = rows.iter().map(|r| r.0).filter(|&p| p > 1 && p != me && sid(p) == leader).collect();
    // what they started, also when it left the session (a setsid'd child whose parent is still here)
    loop {
        let more: Vec<i32> = rows.iter().filter(|(p, pp)| *p > 1 && *p != me && found.contains(pp) && !found.contains(p)).map(|r| r.0).collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

#[cfg(not(unix))]
pub fn of_session(_leader: u32) -> Vec<Proc> {
    vec![]
}

/// The ones still there (same pid, same session).
#[cfg(unix)]
fn alive(procs: &[Proc]) -> Vec<Proc> {
    procs.iter().copied().filter(|p| sid_of(p.pid) == p.sid).collect()
}

#[cfg(unix)]
fn signal(procs: &[Proc], sig: i32) {
    for p in alive(procs) {
        // SAFETY: a plain signal to a process checked just now to be in the terminal's session.
        unsafe {
            libc::kill(p.pid, sig);
        }
    }
}

/// End `procs`: the hangup a closing terminal gives and SIGTERM (an interactive shell ignores
/// SIGTERM, a server may ignore SIGHUP), then SIGKILL for whatever is still there after `grace`.
/// Blocks for up to `grace`.
#[cfg(unix)]
pub fn end(procs: &[Proc], grace: Duration) {
    if procs.is_empty() {
        return;
    }
    signal(procs, libc::SIGHUP);
    signal(procs, libc::SIGTERM);
    let until = Instant::now() + grace;
    while Instant::now() < until {
        if alive(procs).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    signal(procs, libc::SIGKILL);
}

#[cfg(not(unix))]
pub fn end(_procs: &[Proc], _grace: std::time::Duration) {}

/// Windows: end `pid` and the processes it started (while it still runs: the tree is followed
/// through it).
#[cfg(windows)]
pub fn kill_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .status();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_command_in_its_own_group_ends_too() {
        // like an agent: it leads a group, and its command another one (`set -m`)
        let mut c = tokio::process::Command::new("/bin/sh");
        c.args(["-c", "set -m; sleep 47 & echo $!; wait"]).process_group(0).stdout(std::process::Stdio::piped());
        let mut c = c.spawn().unwrap();
        let mut line = String::new();
        tokio::io::AsyncBufReadExt::read_line(&mut tokio::io::BufReader::new(c.stdout.take().unwrap()), &mut line).await.unwrap();
        let command: i32 = line.trim().parse().unwrap();
        end_group(c.id().unwrap()).await;
        let _ = c.wait().await;
        assert_eq!(sid_of(command), -1, "it's gone");
    }

    #[test]
    fn members_are_the_session_and_what_it_started() {
        // 100 leads the terminal's session; 101 and 102 are in it; 103 left it (setsid) but its
        // parent 101 is still there; 104 is 103's child; 200 is another session; 300 a detached
        // daemon (ssh's master) whose parent is launchd; 50 is DevCat.
        let rows = [(100, 50), (101, 100), (102, 101), (103, 101), (104, 103), (200, 1), (201, 200), (300, 1), (50, 1)];
        let sid = |p: i32| match p {
            100..=102 => 100,
            103 | 104 => 103,
            200 | 201 => 200,
            300 => 300,
            _ => 1,
        };
        let mut got = members(100, 50, &rows, sid);
        got.sort();
        assert_eq!(got, vec![100, 101, 102, 103, 104]);
    }

    #[test]
    fn a_tree_leaves_out_who_only_has_an_old_parents_pid() {
        // 100 started 101, 101 started 102; 200 is older than 100: its parent had the pid 100 before
        let rows = [(100, 50), (101, 100), (102, 101), (200, 100), (201, 200), (50, 100)];
        let started = |p: u32| match p {
            100 => Some(10),
            101 => Some(11),
            102 => Some(11),
            200 => Some(3),
            201 => Some(20),
            50 => Some(12),
            _ => None,
        };
        let mut got = tree(100, 50, &rows, started);
        got.sort();
        assert_eq!(got, vec![100, 101, 102]);
        assert!(tree(50, 50, &rows, started).is_empty() && tree(999, 50, &rows, started).is_empty());
    }

    #[test]
    fn never_devcat_or_launchd() {
        // even when DevCat or pid 1 would appear to be in the session
        let rows = [(1, 0), (50, 1), (100, 50), (101, 50)];
        let mut got = members(100, 50, &rows, |_| 100);
        got.sort();
        assert_eq!(got, vec![100, 101]);
    }

    #[test]
    fn ends_a_whole_session_including_what_ignores_sigterm() {
        use std::os::unix::process::CommandExt;
        // a leader with its own session, a child that ignores SIGHUP and SIGTERM, and a grandchild
        let mut leader = std::process::Command::new("/bin/sh");
        leader.args(["-c", "sh -c 'trap \"\" HUP TERM; sleep 60 & wait' & sleep 60 & wait"]);
        // SAFETY: setsid in the child before exec, as portable-pty does.
        unsafe {
            leader.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = leader.spawn().unwrap();
        let pid = child.id();
        let until = Instant::now() + Duration::from_secs(5);
        let mut procs = of_session(pid);
        while procs.len() < 4 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            procs = of_session(pid);
        }
        assert!(procs.len() >= 4, "found {procs:?}");
        end(&procs, Duration::from_millis(500));
        let _ = child.wait();
        let until = Instant::now() + Duration::from_secs(2);
        while !alive(&procs).is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(alive(&procs).is_empty(), "still running: {:?}", alive(&procs));
        assert!(of_session(pid).is_empty());
    }
}
