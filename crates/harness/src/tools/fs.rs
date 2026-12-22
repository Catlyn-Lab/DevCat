//! File tools: read, write, edit (string replacement, see [`super::edit`]), glob and grep. Searches respect
//! `.gitignore` and skip hidden folders like `.git`.
use super::{Tool, ToolCtx, ToolOutput, inside, resolve, str_arg};
use crate::approval::Kind;
use crate::message::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::Path;

pub const READ_LINES: usize = 2000;
const LINE_CHARS: usize = 2000;
/// Most files `glob` lists and matches `grep` shows.
pub const MAX_HITS: usize = 200;
/// Characters one `read` returns at most, a little under the output limit ([`super::MAX_OUTPUT`]),
/// so it ends on a whole line and says where to go on.
const READ_BUDGET: usize = super::MAX_OUTPUT - 1_000;

fn edit_kind(input: &Value, ctx: &ToolCtx) -> Kind {
    match input.get("path").and_then(Value::as_str) {
        Some(p) if inside(ctx, &resolve(ctx, p)) => Kind::Edit,
        _ => Kind::EditOutside,
    }
}

fn path_summary(input: &Value) -> String {
    input.get("path").and_then(Value::as_str).unwrap_or("?").to_string()
}

/// Whether a file's start looks binary (a NUL byte): `read` and `grep` skip it.
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

/// What to do with a file `read` can't show: write a small extraction script, like a person would.
pub fn binary_hint(path: &Path, size: usize) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let how = match ext.as_str() {
        "pdf" => "Extract its text with a script, e.g. `python -c \"import pypdf,sys; print('\n'.join(p.extract_text() or '' for p in pypdf.PdfReader(sys.argv[1]).pages))\" FILE` or `pdftotext FILE -`.",
        "docx" => "Extract its text with a script, e.g. python-docx (`docx.Document(FILE).paragraphs`).",
        "xlsx" | "xlsm" | "xls" => "Read it with a script, e.g. openpyxl or pandas (`pandas.read_excel(FILE)`), printing only the sheets and rows you need.",
        "pptx" => "Extract its text with a script, e.g. python-pptx.",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => "It's an image: if the user attached it, it's in their message for you to see; otherwise use a script (e.g. Pillow) for size or metadata.",
        "zip" | "gz" | "tar" | "7z" => "List or extract it with a script or the shell (`tar -tf`, `python -m zipfile -l`).",
        "sqlite" | "db" => "Query it with `sqlite3` or Python's sqlite3 module.",
        _ => "If you need what's inside, write a small script that converts it to text.",
    };
    format!("{} is a binary file ({size} bytes), so `read` can't show it. {how} Run scripts with `shell`; if a library is missing, ask the user before installing it.", path.display())
}

pub struct Read;

#[async_trait]
impl Tool for Read {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read".into(),
            description: format!(
                "Read a text file. Returns numbered lines (`  12\\tcode`). Reads up to {READ_LINES} lines (fewer when they're long; it says where it stopped); use `offset` (1-based first line) and `limit` for more. On a folder, lists its entries."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path, relative to the project or absolute" },
                    "offset": { "type": "integer", "minimum": 1 },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "required": ["path"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Read
    }
    fn concurrent(&self, _: &Value, _: &ToolCtx) -> bool {
        true
    }
    fn summary(&self, input: &Value) -> String {
        path_summary(input)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let path = match str_arg(&input, "path") {
            Ok(p) => resolve(ctx, p),
            Err(e) => return e,
        };
        if path.is_dir() {
            return list_dir(&path).await;
        }
        let bytes = match tokio::fs::read(&path).await {
            Ok(b) => b,
            Err(e) => return ToolOutput::err(format!("Can't read {}: {e}", path.display())),
        };
        if looks_binary(&bytes) {
            return ToolOutput::err(binary_hint(&path, bytes.len()));
        }
        numbered(&String::from_utf8_lossy(&bytes), &input)
    }
}

/// What `read` shows of a text file: numbered lines from `offset` (1-based), at most `limit`
/// (both from the call's input), with a note when there's more.
pub fn numbered(text: &str, input: &Value) -> ToolOutput {
    let offset = input.get("offset").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
    let limit = input.get("limit").and_then(Value::as_u64).map(|l| l as usize).unwrap_or(READ_LINES);
    let total = text.lines().count();
    if total == 0 {
        return ToolOutput::ok("(empty file)");
    }
    if offset > total {
        return ToolOutput::err(format!("The file has only {total} lines."));
    }
    let mut out = String::new();
    let mut last = offset - 1;
    // whole lines up to the budget: the model learns exactly where to go on, instead of
    // getting the middle of the file cut out by the general truncation
    let mut full = false;
    for (i, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line: String = if line.chars().count() > LINE_CHARS { format!("{}…", line.chars().take(LINE_CHARS).collect::<String>()) } else { line.to_string() };
        let numbered = format!("{:>6}\t{line}\n", i + 1);
        if out.len() + numbered.len() > READ_BUDGET && i + 1 > offset {
            full = true;
            break;
        }
        out.push_str(&numbered);
        last = i + 1;
    }
    if last < total {
        let why = if full { format!("that's as much as one read returns (about {} KB)", READ_BUDGET / 1000) } else { format!("{} lines asked for", last + 1 - offset) };
        out.push_str(&format!("\n(showing lines {offset}-{last} of {total}: {why}; use offset {} to continue)", last + 1));
    }
    ToolOutput::ok(out)
}

async fn list_dir(path: &Path) -> ToolOutput {
    let mut rd = match tokio::fs::read_dir(path).await {
        Ok(r) => r,
        Err(e) => return ToolOutput::err(format!("Can't list {}: {e}", path.display())),
    };
    let mut names = Vec::new();
    while let Ok(Some(e)) = rd.next_entry().await {
        let dir = e.file_type().await.map(|t| t.is_dir()).unwrap_or(false);
        names.push(format!("{}{}", e.file_name().to_string_lossy(), if dir { "/" } else { "" }));
    }
    names.sort();
    ToolOutput::ok(if names.is_empty() { "(empty folder)".to_string() } else { names.join("\n") })
}

pub struct Write;

#[async_trait]
impl Tool for Write {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write".into(),
            description: "Create a file, or replace a file's whole content. Creates missing folders. Prefer `edit` for changing part of an existing file. To write over a file that exists, `read` it first in this chat: a write over a file you haven't read, or that changed since you did, is refused.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file. Give it first, before `content`: the user sees what you're writing" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }),
        }
    }
    fn kind(&self, input: &Value, ctx: &ToolCtx) -> Kind {
        edit_kind(input, ctx)
    }
    fn summary(&self, input: &Value) -> String {
        path_summary(input)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let (path, content) = match (str_arg(&input, "path"), str_arg(&input, "content")) {
            (Ok(p), Ok(c)) => (resolve(ctx, p), c),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        if let Some(dir) = path.parent()
            && let Err(e) = tokio::fs::create_dir_all(dir).await {
                return ToolOutput::err(format!("Can't create {}: {e}", dir.display()));
            }
        let existed = path.exists();
        match tokio::fs::write(&path, content).await {
            Ok(()) => ToolOutput::ok(format!("{} {} ({} lines).", if existed { "Replaced" } else { "Created" }, path.display(), content.lines().count())),
            Err(e) => ToolOutput::err(format!("Can't write {}: {e}", path.display())),
        }
    }
}

pub struct Edit;

/// The changes an `edit` call asks for: `edits`, or the one `old_string` / `new_string`.
pub fn changes(input: &Value) -> Result<Vec<super::edit::Change<'_>>, ToolOutput> {
    use super::edit::Change;
    let all = |v: &Value| v.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
    if let Some(list) = input.get("edits").filter(|e| !e.is_null()) {
        let Some(list) = list.as_array().filter(|l| !l.is_empty()) else {
            return Err(ToolOutput::err("`edits` must be a non-empty list of {old_string, new_string}."));
        };
        return list
            .iter()
            .enumerate()
            .map(|(i, e)| match (e.get("old_string").and_then(Value::as_str), e.get("new_string").and_then(Value::as_str)) {
                (Some(old), Some(new)) => Ok(Change { old, new, all: all(e) }),
                _ => Err(ToolOutput::err(format!("edits[{i}] needs `old_string` and `new_string` (strings)."))),
            })
            .collect();
    }
    match (str_arg(input, "old_string"), str_arg(input, "new_string")) {
        (Ok(old), Ok(new)) => Ok(vec![Change { old, new, all: all(input) }]),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

#[async_trait]
impl Tool for Edit {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit".into(),
            description: "Replace text in a file. `old_string` must appear exactly once (include enough surrounding lines to make it unique), unless `replace_all` is true. Read the file first and copy the text with its indentation. To make several changes to one file, pass them as `edits` instead: each is matched against the file as it is now, they must not overlap, and either all are made or none. Keep each `old_string` short: just the lines that change and enough around them to be unique.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file. Give it first" },
                    "old_string": { "type": "string", "description": "The text to replace (one change)" },
                    "new_string": { "type": "string", "description": "What to put in its place" },
                    "replace_all": { "type": "boolean", "description": "Replace every occurrence of `old_string`" },
                    "edits": {
                        "type": "array",
                        "description": "Several changes to this file, instead of `old_string` / `new_string`",
                        "items": {
                            "type": "object",
                            "properties": {
                                "old_string": { "type": "string" },
                                "new_string": { "type": "string" },
                                "replace_all": { "type": "boolean" }
                            },
                            "required": ["old_string", "new_string"]
                        }
                    }
                },
                "required": ["path"]
            }),
        }
    }
    fn kind(&self, input: &Value, ctx: &ToolCtx) -> Kind {
        edit_kind(input, ctx)
    }
    fn summary(&self, input: &Value) -> String {
        path_summary(input)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let path = match str_arg(&input, "path") {
            Ok(p) => resolve(ctx, p),
            Err(e) => return e,
        };
        let changes = match changes(&input) {
            Ok(c) => c,
            Err(e) => return e,
        };
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return ToolOutput::err(format!("Can't read {}: {e}", path.display())),
        };
        let (updated, done) = match edited(&text, &changes, &input, &path.display().to_string()) {
            Ok(r) => r,
            Err(e) => return e,
        };
        match tokio::fs::write(&path, &updated).await {
            Ok(()) => ToolOutput::ok(format!("Edited {}{done}", path.display())),
            Err(e) => ToolOutput::err(format!("Can't write {}: {e}", path.display())),
        }
    }
}

/// `text` with an `edit` call's `changes` made (see [`super::edit::apply`]). Returns the new
/// text and the rest of the success message after the file's name (" (2 replacements)." and a
/// note when matching had to be forgiving); `shown` names the file in errors.
pub fn edited(text: &str, changes: &[super::edit::Change], input: &Value, shown: &str) -> Result<(String, String), ToolOutput> {
    let many = input.get("edits").is_some_and(Value::is_array);
    let label = |i: usize| if many { format!("edits[{i}]") } else { "`old_string`".to_string() };
    let applied = super::edit::apply(text, changes, label).map_err(|why| ToolOutput::err(format!("{} (in {shown}). Nothing was changed.", why.trim_end_matches('.'))))?;
    let n = applied.replacements;
    let mut done = format!(" ({n} replacement{}).", if n == 1 { "" } else { "s" });
    if applied.fuzzy > 0 {
        done.push_str(" Some of the text matched only after ignoring whitespace or indentation, typographic quotes, dashes or spaces, or a level of backslash escaping; the lines you replaced now have exactly your `new_string`, re-indented to fit where the indentation differed and with its escapes read the same way where those differed.");
    }
    Ok((applied.text, done))
}

/// Files under `root` (respecting .gitignore), with their path relative to `root`.
/// The files under `root`, without the ones a deny rule keeps from the agent.
fn walk(root: &Path, ctx: ToolCtx) -> impl Iterator<Item = (std::path::PathBuf, String)> {
    let root2 = root.to_path_buf();
    let hides = ctx.rules.hides_any();
    ignore::WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .require_git(false)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(move |e| !hides || !ctx.rules.hides(&ctx, e.path()))
        .map(move |e| {
            let rel = e.path().strip_prefix(&root2).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            (e.into_path(), rel)
        })
}

pub struct Glob;

#[async_trait]
impl Tool for Glob {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "glob".into(),
            description: format!("Find files by name pattern, e.g. `**/*.rs` or `src/**/test_*.py`. Respects .gitignore. Newest first, at most {MAX_HITS}."),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string", "description": "Folder to search (default: the project)" }
                },
                "required": ["pattern"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Read
    }
    fn concurrent(&self, _: &Value, _: &ToolCtx) -> bool {
        true
    }
    fn summary(&self, input: &Value) -> String {
        input.get("pattern").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let pattern = match str_arg(&input, "pattern") {
            Ok(p) => p.to_string(),
            Err(e) => return e,
        };
        let root = input.get("path").and_then(Value::as_str).map(|p| resolve(ctx, p)).unwrap_or_else(|| ctx.cwd.clone());
        let matches = match name_matcher(&pattern) {
            Ok(m) => m,
            Err(e) => return e,
        };
        let ctx = ctx.clone();
        let hits = tokio::task::spawn_blocking(move || {
            let mut hits: Vec<(std::time::SystemTime, String)> = walk(&root, ctx)
                .filter(|(_, rel)| matches(rel))
                .map(|(p, rel)| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), rel))
                .collect();
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            hits
        })
        .await
        .unwrap_or_default();
        if hits.is_empty() {
            return ToolOutput::ok("No files match.");
        }
        let more = hits.len().saturating_sub(MAX_HITS);
        let mut out = hits.into_iter().take(MAX_HITS).map(|(_, r)| r).collect::<Vec<_>>().join("\n");
        if more > 0 {
            out.push_str(&format!("\n(and {more} more; narrow the pattern)"));
        }
        ToolOutput::ok(out)
    }
}

/// `glob`'s pattern as a test on a relative path (`/`-separated): a bare `*.rs` matches anywhere.
pub fn name_matcher(pattern: &str) -> Result<impl Fn(&str) -> bool + Send + Sync + 'static, ToolOutput> {
    let matcher = globset::GlobBuilder::new(pattern).literal_separator(false).build().map_err(|e| ToolOutput::err(format!("Bad pattern: {e}")))?.compile_matcher();
    // a bare "*.rs" means anywhere, like most tools
    let anywhere = (!pattern.contains('/')).then(|| globset::Glob::new(&format!("**/{pattern}")).ok()).flatten().map(|g| g.compile_matcher());
    Ok(move |rel: &str| matcher.is_match(rel) || anywhere.as_ref().is_some_and(|m| m.is_match(rel)))
}

/// `grep`'s `glob` filter (`*.ts` anywhere, or a path pattern with `/`).
pub fn file_filter(glob: &str) -> Result<globset::GlobMatcher, ToolOutput> {
    globset::Glob::new(&if glob.contains('/') { glob.to_string() } else { format!("**/{glob}") }).map(|g| g.compile_matcher()).map_err(|e| ToolOutput::err(format!("Bad glob: {e}")))
}

/// One `grep` hit as the model sees it: `path:line: text`, long lines cut.
pub fn hit(rel: &str, line_no: usize, line: &str) -> String {
    let line = line.trim_end();
    let line: String = if line.chars().count() > 300 { format!("{}…", line.chars().take(300).collect::<String>()) } else { line.to_string() };
    format!("{rel}:{line_no}: {line}")
}

pub struct Grep;

#[async_trait]
impl Tool for Grep {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "grep".into(),
            description: format!("Search file contents with a regular expression (Rust regex syntax). Returns `path:line: text`, at most {MAX_HITS} matches. Respects .gitignore. `output_mode` `files` or `count` answers where something is without the lines; `context` shows the lines around each match."),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string", "description": "Folder or file to search (default: the project)" },
                    "glob": { "type": "string", "description": "Only files matching this, e.g. `*.ts`" },
                    "type": { "type": "string", "description": "Only files of this type, e.g. `ts`, `rust`, `py` (ripgrep's types)" },
                    "case_insensitive": { "type": "boolean" },
                    "output_mode": { "type": "string", "enum": ["content", "files", "count"], "description": "`content` (default): the matching lines; `files`: only the paths; `count`: matches per file" },
                    "context": { "type": "integer", "description": "Lines to show before and after each match" },
                    "-B": { "type": "integer", "description": "Lines before each match" },
                    "-A": { "type": "integer", "description": "Lines after each match" },
                    "multiline": { "type": "boolean", "description": "Match across lines (`.` matches a line break too)" }
                },
                "required": ["pattern"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Read
    }
    fn concurrent(&self, _: &Value, _: &ToolCtx) -> bool {
        true
    }
    fn summary(&self, input: &Value) -> String {
        input.get("pattern").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let pattern = match str_arg(&input, "pattern") {
            Ok(p) => p.to_string(),
            Err(e) => return e,
        };
        let flag = |names: &[&str]| names.iter().any(|n| input.get(n).and_then(Value::as_bool) == Some(true));
        let multiline = flag(&["multiline"]);
        let re = match regex::RegexBuilder::new(&pattern).case_insensitive(flag(&["case_insensitive", "-i"])).multi_line(multiline).dot_matches_new_line(multiline).build() {
            Ok(r) => r,
            Err(e) => return ToolOutput::err(format!("Bad regex: {e}")),
        };
        let mode = match input.get("output_mode").and_then(Value::as_str).unwrap_or("content") {
            "content" => GrepMode::Content,
            // (Claude Code's name for it)
            "files" | "files_with_matches" => GrepMode::Files,
            "count" => GrepMode::Count,
            other => return ToolOutput::err(format!("Unknown output_mode \"{other}\": use content, files or count.")),
        };
        let lines = |names: &[&str]| names.iter().find_map(|n| input.get(n).and_then(Value::as_u64)).map(|n| n.min(MAX_CONTEXT) as usize);
        let around = lines(&["context", "-C"]).unwrap_or(0);
        let (before, after) = (lines(&["-B"]).unwrap_or(around), lines(&["-A"]).unwrap_or(around));
        let filter = match input.get("glob").and_then(Value::as_str).map(file_filter).transpose() {
            Ok(f) => f,
            Err(e) => return e,
        };
        let types = match input.get("type").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            Some(t) => match ignore::types::TypesBuilder::new().add_defaults().select(t).build() {
                Ok(t) => Some(t),
                Err(_) => return ToolOutput::err(format!("Unknown file type \"{t}\". Use `glob` instead, e.g. `*.{t}`.")),
            },
            None => None,
        };
        let root = input.get("path").and_then(Value::as_str).map(|p| resolve(ctx, p)).unwrap_or_else(|| ctx.cwd.clone());
        let ctx = ctx.clone();
        let (out, shown, total) = tokio::task::spawn_blocking(move || {
            let files: Vec<(std::path::PathBuf, String)> = if root.is_file() {
                let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                vec![(root.clone(), name)]
            } else {
                walk(&root, ctx).collect()
            };
            let mut out: Vec<String> = Vec::new();
            // matches (files, in the modes that list files): how many are in `out`, and in all
            let (mut shown, mut total) = (0usize, 0usize);
            for (path, rel) in files {
                if filter.as_ref().is_some_and(|f| !f.is_match(&rel)) || types.as_ref().is_some_and(|t| !t.matched(&path, false).is_whitelist()) {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else { continue };
                if looks_binary(&bytes) {
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                let found = matches(&re, &text, multiline);
                if found.is_empty() {
                    continue;
                }
                if mode != GrepMode::Content {
                    total += 1;
                    if shown < MAX_HITS {
                        shown += 1;
                        out.push(if mode == GrepMode::Count { format!("{rel}: {}", found.len()) } else { rel });
                    }
                    continue;
                }
                total += found.len();
                let take = found.len().min(MAX_HITS - shown);
                shown += take;
                if take > 0 {
                    show(&mut out, &rel, &text.lines().collect::<Vec<_>>(), &found[..take], before, after);
                }
            }
            (out, shown, total)
        })
        .await
        .unwrap_or_default();
        if out.is_empty() {
            return ToolOutput::ok("No matches.");
        }
        let mut out = out.join("\n");
        if total > shown {
            out.push_str(&format!("\n({total} {} in all; showing the first {shown})", if mode == GrepMode::Content { "matches" } else { "files" }));
        }
        ToolOutput::ok(out)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum GrepMode {
    Content,
    Files,
    Count,
}

/// Lines `grep` shows on each side of a match at most.
const MAX_CONTEXT: u64 = 50;
/// Lines shown of one match that spans several.
const MAX_SPAN: usize = 20;

/// The first and last line (from 0) of each match in `text`: a line that matches, or, `multiline`,
/// where a match in the whole text starts and ends.
fn matches(re: &regex::Regex, text: &str, multiline: bool) -> Vec<(usize, usize)> {
    if !multiline {
        return text.lines().enumerate().filter(|(_, l)| re.is_match(l)).map(|(i, _)| (i, i)).collect();
    }
    let breaks: Vec<usize> = text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i).collect();
    let line_of = |at: usize| breaks.partition_point(|&b| b < at);
    let last = text.lines().count().saturating_sub(1);
    re.find_iter(text).map(|m| (line_of(m.start()).min(last), line_of(m.end().saturating_sub(1).max(m.start())).min(last))).collect()
}

/// Matches with the lines around them: `path:line: text`, and `path-line- text` for a line that's
/// only context, with `--` between parts that don't touch.
fn show(out: &mut Vec<String>, rel: &str, lines: &[&str], found: &[(usize, usize)], before: usize, after: usize) {
    let hits: std::collections::BTreeSet<usize> = found.iter().flat_map(|&(a, b)| a..=b.min(a + MAX_SPAN - 1)).collect();
    if before + after == 0 {
        out.extend(hits.iter().filter_map(|&i| Some(hit(rel, i + 1, lines.get(i)?))));
        return;
    }
    let all: std::collections::BTreeSet<usize> = hits.iter().flat_map(|&i| i.saturating_sub(before)..=(i + after).min(lines.len().saturating_sub(1))).collect();
    let mut last = None;
    for i in all {
        if last.map_or(!out.is_empty(), |l| l + 1 != i) {
            out.push("--".into());
        }
        last = Some(i);
        let Some(line) = lines.get(i) else { continue };
        out.push(if hits.contains(&i) { hit(rel, i + 1, line) } else { hit(rel, i + 1, line).replacen(&format!("{rel}:{}:", i + 1), &format!("{rel}-{}-", i + 1), 1) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (std::path::PathBuf, ToolCtx) {
        let dir = std::env::temp_dir().join(format!("devcat-harness-fs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {\r\n    println!(\"hi\");\r\n}\r\n").unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").unwrap();
        std::fs::write(dir.join("target/junk.rs"), "fn main() {}\n").unwrap();
        (dir.clone(), ToolCtx::at(dir))
    }

    #[tokio::test]
    async fn read_edit_write() {
        let (dir, ctx) = project();
        let r = Read.run(json!({ "path": "src/main.rs" }), &ctx).await;
        assert_eq!(r.content, "     1\tfn main() {\n     2\t    println!(\"hi\");\n     3\t}\n");

        // \n in the edit, CRLF in the file: still matches, file stays CRLF
        let e = Edit.run(json!({ "path": "src/main.rs", "old_string": "fn main() {\n    println!(\"hi\");", "new_string": "fn main() {\n    println!(\"hello\");" }), &ctx).await;
        assert!(!e.is_error, "{}", e.content);
        assert_eq!(std::fs::read_to_string(dir.join("src/main.rs")).unwrap(), "fn main() {\r\n    println!(\"hello\");\r\n}\r\n");

        let dup = Edit.run(json!({ "path": "src/lib.rs", "old_string": "pub fn", "new_string": "fn" }), &ctx).await;
        assert!(dup.is_error && dup.content.contains("appears 2 times"));
        let all = Edit.run(json!({ "path": "src/lib.rs", "old_string": "pub fn", "new_string": "fn", "replace_all": true }), &ctx).await;
        assert!(!all.is_error);
        let missing = Edit.run(json!({ "path": "src/lib.rs", "old_string": "nope", "new_string": "x" }), &ctx).await;
        assert!(missing.is_error && missing.content.contains("not found"));
        // several changes in one call; one that's wrong leaves the file as it was
        std::fs::write(dir.join("src/lib.rs"), "fn a() {}\nfn b() {}\n").unwrap();
        let bad = Edit.run(json!({ "path": "src/lib.rs", "edits": [{ "old_string": "fn a", "new_string": "fn x" }, { "old_string": "fn zz", "new_string": "fn y" }] }), &ctx).await;
        assert!(bad.is_error && bad.content.contains("edits[1] was not found") && bad.content.contains("Nothing was changed"), "{}", bad.content);
        assert_eq!(std::fs::read_to_string(dir.join("src/lib.rs")).unwrap(), "fn a() {}\nfn b() {}\n");
        let two = Edit.run(json!({ "path": "src/lib.rs", "edits": [{ "old_string": "fn a", "new_string": "fn x" }, { "old_string": "fn b", "new_string": "fn y" }] }), &ctx).await;
        assert!(!two.is_error && two.content.contains("2 replacements"), "{}", two.content);
        assert_eq!(std::fs::read_to_string(dir.join("src/lib.rs")).unwrap(), "fn x() {}\nfn y() {}\n");
        assert!(Edit.run(json!({ "path": "src/lib.rs", "edits": [] }), &ctx).await.is_error);
        // a curly quote the model typed straight
        std::fs::write(dir.join("src/q.rs"), "let s = \u{201C}hi\u{201D};\n").unwrap();
        let q = Edit.run(json!({ "path": "src/q.rs", "old_string": "let s = \"hi\";", "new_string": "let s = \"hello\";" }), &ctx).await;
        assert!(!q.is_error && q.content.contains("ignoring whitespace"), "{}", q.content);
        assert_eq!(std::fs::read_to_string(dir.join("src/q.rs")).unwrap(), "let s = \"hello\";\n");

        let w = Write.run(json!({ "path": "docs/new/readme.md", "content": "# Hi\n" }), &ctx).await;
        assert!(w.content.starts_with("Created"), "{}", w.content);
        assert_eq!(Write.kind(&json!({ "path": "../elsewhere.txt" }), &ctx), Kind::EditOutside);
        assert_eq!(Write.kind(&json!({ "path": "a.txt" }), &ctx), Kind::Edit);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_read_of_long_lines_stops_on_a_whole_line_and_says_where() {
        let (dir, ctx) = project();
        let line = "x".repeat(1_500);
        std::fs::write(dir.join("big.txt"), format!("{line}\n").repeat(100)).unwrap();
        let r = Read.run(json!({ "path": "big.txt" }), &ctx).await;
        assert!(r.content.len() <= crate::tools::MAX_OUTPUT, "{}", r.content.len());
        let shown = r.content.lines().filter(|l| l.contains('\t')).count();
        assert!(shown > 10 && shown < 100);
        assert!(r.content.ends_with(&format!("use offset {} to continue)", shown + 1)), "{}", &r.content[r.content.len() - 200..]);
        let next = Read.run(json!({ "path": "big.txt", "offset": shown + 1 }), &ctx).await;
        assert!(next.content.starts_with(&format!("{:>6}\t", shown + 1)));
        // a limit that's reached first says so
        let few = Read.run(json!({ "path": "big.txt", "limit": 2 }), &ctx).await;
        assert!(few.content.ends_with("(showing lines 1-2 of 100: 2 lines asked for; use offset 3 to continue)"), "{}", few.content);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn grep_shows_context_files_counts_types_and_matches_across_lines() {
        let (dir, ctx) = project();
        std::fs::write(dir.join("g.rs"), "one\ntwo\nhit a\nfour\nfive\nsix\nseven\nhit b\n").unwrap();
        std::fs::write(dir.join("g.py"), "hit c\nhit d\n").unwrap();
        let run = |v: Value| {
            let ctx = &ctx;
            async move {
                let r = Grep.run(v, ctx).await;
                assert!(!r.is_error, "{}", r.content);
                r.content
            }
        };
        assert_eq!(run(json!({ "pattern": "^hit", "glob": "g.rs", "context": 1 })).await, "g.rs-2- two\ng.rs:3: hit a\ng.rs-4- four\n--\ng.rs-7- seven\ng.rs:8: hit b");
        assert_eq!(run(json!({ "pattern": "hit a", "glob": "g.rs", "-A": 2 })).await, "g.rs:3: hit a\ng.rs-4- four\ng.rs-5- five");
        assert_eq!(run(json!({ "pattern": "hit a", "glob": "g.rs", "-B": 1 })).await, "g.rs-2- two\ng.rs:3: hit a");
        let mut files: Vec<String> = run(json!({ "pattern": "^hit", "output_mode": "files" })).await.lines().map(String::from).collect();
        files.sort();
        assert_eq!(files, ["g.py", "g.rs"]);
        assert_eq!(run(json!({ "pattern": "^hit", "output_mode": "count", "type": "py" })).await, "g.py: 2");
        assert_eq!(run(json!({ "pattern": "^hit", "type": "py" })).await, "g.py:1: hit c\ng.py:2: hit d");
        assert_eq!(run(json!({ "pattern": "four.six", "glob": "g.rs" })).await, "No matches.");
        assert_eq!(run(json!({ "pattern": "four.*?six", "glob": "g.rs", "multiline": true })).await, "g.rs:4: four\ng.rs:5: five\ng.rs:6: six");
        assert!(Grep.run(json!({ "pattern": "x", "type": "nope" }), &ctx).await.is_error);
        assert!(Grep.run(json!({ "pattern": "x", "output_mode": "nope" }), &ctx).await.is_error);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn glob_and_grep_respect_gitignore() {
        let (dir, ctx) = project();
        let g = Glob.run(json!({ "pattern": "*.rs" }), &ctx).await;
        let mut found: Vec<&str> = g.content.lines().collect();
        found.sort();
        assert_eq!(found, vec!["src/lib.rs", "src/main.rs"]);

        let r = Grep.run(json!({ "pattern": "fn (a|main)", "glob": "*.rs" }), &ctx).await;
        let mut lines: Vec<&str> = r.content.lines().collect();
        lines.sort();
        assert_eq!(lines, vec!["src/lib.rs:1: pub fn a() {}", "src/main.rs:1: fn main() {"]);
        let none = Grep.run(json!({ "pattern": "zzz" }), &ctx).await;
        assert_eq!(none.content, "No matches.");
        let _ = std::fs::remove_dir_all(dir);
    }
}
