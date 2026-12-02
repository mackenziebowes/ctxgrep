//! ctxgrep: grep over every Claude Code and Antigravity session on this machine. One SQLite store (spans + FTS5)
//! built from raw transcripts (~/.claude/projects and ~/.gemini/antigravity*/brain), which stay the source of truth;
//! `ctxgrep rebuild` makes the store again from them.
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// Longest text kept per span, in bytes; `bytes` keeps the real length. A choice for today, to keep the store small.
const MAX_TEXT: usize = 100_000;

const SCHEMA: &str = "
create table if not exists sessions(
  session_id text primary key, agent text, model text, cwd text,
  started_at text, ended_at text, file text, parent_session text);
create table if not exists spans(
  id integer primary key, session_id text not null, ts text, turn integer not null, uuid text, parent_uuid text,
  role text not null, tool text, use_id text, text text not null, bytes integer not null);
create index if not exists spans_session on spans(session_id, turn);
create index if not exists spans_use on spans(use_id);
create index if not exists spans_ts on spans(ts);
create virtual table if not exists spans_fts using fts5(text, content='spans', content_rowid='id');
create trigger if not exists spans_ai after insert on spans begin
  insert into spans_fts(rowid, text) values (new.id, new.text); end;
create table if not exists offsets(file text primary key, bytes_read integer not null, lines integer not null);
";

fn home() -> PathBuf { PathBuf::from(std::env::var("HOME").expect("HOME is not set")) }
fn db_path() -> PathBuf {
    std::env::var("CTXGREP_DB").map(PathBuf::from).unwrap_or_else(|_| home().join(".local/share/ctxgrep/ctxgrep.db"))
}
fn src_dirs() -> Vec<PathBuf> {
    if let Ok(v) = std::env::var("CTXGREP_SRC") {
        return v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let h = home();
    vec![
        h.join(".claude/projects"),
        h.join(".gemini/antigravity/brain"),
        h.join(".gemini/antigravity-cli/brain"),
        h.join(".gemini/antigravity-ide/brain"),
    ]
}

/// Open the store for writing, making its folder and tables if needed; the error says which step failed.
fn try_open() -> Result<Connection, String> {
    let p = db_path();
    let dir = p.parent().ok_or_else(|| format!("{} has no folder", p.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("make folder {}: {e}", dir.display()))?;
    let c = Connection::open(&p).map_err(|e| format!("open {}: {e}", p.display()))?;
    c.execute_batch("pragma journal_mode=wal; pragma synchronous=normal; pragma busy_timeout=5000;").map_err(|e| format!("set up {}: {e}", p.display()))?;
    c.execute_batch(SCHEMA).map_err(|e| format!("write {}: {e}", p.display()))?;
    Ok(c)
}

fn open() -> Connection { try_open().unwrap_or_else(|e| die(&e)) }

/// `ctxgrep doctor`: one line per check, `ok` or what to fix; exit 1 if any check fails.
fn doctor() -> ! {
    let mut failed = false;
    let mut line = |ok: bool, name: &str, msg: String| {
        println!("{}  {name}: {msg}", if ok { "ok  " } else { "FAIL" });
        failed |= !ok;
    };

    // 1. the binary runs, and its SQLite has the full-text search the store needs
    let fts = Connection::open_in_memory().map_err(|e| e.to_string())
        .and_then(|c| c.execute_batch("create virtual table t using fts5(x)").map_err(|e| e.to_string())
            .map(|_| rusqlite::version().to_string()));
    match fts {
        Ok(v) => line(true, "binary", format!("ctxgrep {} runs; SQLite {v} with FTS5", env!("CARGO_PKG_VERSION"))),
        Err(e) => line(false, "binary", format!("SQLite has no FTS5 ({e}); rebuild with `cargo build --release` from a clean clone")),
    }

    // 2. at least one source folder exists and has transcripts
    let srcs = src_dirs();
    let existing: Vec<&PathBuf> = srcs.iter().filter(|d| d.is_dir()).collect();
    if existing.is_empty() {
        let listed = srcs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ");
        line(false, "source", format!("none of {listed} is a folder; run Claude Code or Antigravity once, or set CTXGREP_SRC to the folder(s) that hold your .jsonl transcripts"));
    } else {
        let mut total = 0usize;
        let mut with_files = Vec::new();
        for d in &existing {
            let mut files = Vec::new();
            jsonl_files(d, &mut files);
            if !files.is_empty() {
                total += files.len();
                with_files.push(format!("{} ({})", d.display(), files.len()));
            }
        }
        if total == 0 {
            let listed = existing.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ");
            line(false, "source", format!("{listed} has no .jsonl transcripts; have a conversation first, or point CTXGREP_SRC at the right folder"));
        } else {
            line(true, "source", format!("{total} transcript files in {}", with_files.join(", ")));
        }
    }

    // 3. the store can be written (taking the write lock fails on a read-only file or folder)
    let p = db_path();
    let store = try_open().and_then(|c| c.execute_batch("begin immediate; rollback;").map_err(|e| format!("lock {}: {e}", p.display())).map(|_| c));
    match &store {
        Ok(_) => line(true, "store", format!("{} is writable", p.display())),
        Err(e) => line(false, "store", format!("{e}; make that folder writable, or set CTXGREP_DB to a path you can write")),
    }

    // 4. the index has something in it
    match store.and_then(|c| c.query_row("select count(*) from spans", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())) {
        Ok(0) => line(false, "index", "the store is empty; run `ctxgrep index` (the first run can take minutes on a large history)".into()),
        Ok(n) => line(true, "index", format!("{n} spans indexed")),
        Err(e) => line(false, "index", format!("can't read the store ({e}); run `ctxgrep rebuild`")),
    }
    std::process::exit(if failed { 1 } else { 0 })
}

fn die(msg: &str) -> ! { eprintln!("ctxgrep: {msg}"); std::process::exit(2) }

fn sidecar_path(p: &Path, suffix: &str) -> PathBuf {
    let mut os = p.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn main() {
    // Stop quietly when the reader goes away (ctxgrep ... | head), as grep does.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL); }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") | Some("help") => print!("{HELP}"),
        Some("-V") | Some("--version") | Some("version") => println!("ctxgrep {}", env!("CARGO_PKG_VERSION")),
        Some("doctor") => doctor(),
        Some("index") => index(&open(), &args[1..]),
        Some("rebuild") => {
            let p = db_path();
            for f in [p.clone(), sidecar_path(&p, "-wal"), sidecar_path(&p, "-shm")] { let _ = std::fs::remove_file(f); }
            index(&open(), &args[1..])
        }
        Some("sql") => sql(&args[1..]),
        Some("session") => session(&args[1..]),
        Some("last") => last(&args[1..]),
        _ => search(&args),
    }
}

const HELP: &str = "ctxgrep: grep over every Claude Code and Antigravity session on this machine (all agents, thinking & tool output included)

  ctxgrep [options] <words>        search; newest first, one hit per line:
                                   <local time>  <agent>  <session>:<turn>  <role>[tool]  <text>
  ctxgrep last [agent]             your previous session's talk, in order: the first call after a clear
  ctxgrep session <session|agent> [--from TURN] [--to TURN] [--talk] [--full]
                                   read one session in order; an agent name means its newest session
  ctxgrep sql \"<select ...>\"       read-only SQL over sessions and spans (tab-separated out)
  ctxgrep index [--cwd DIR] [PATH...]
                                   read what is new in default sources or given paths
  ctxgrep rebuild                  drop the store and read everything again
  ctxgrep doctor                   check the install: one line per check, exit 1 if any fails

Words use full-text syntax: juniper desk (both), \"exact phrase\", juni*, a OR b, a NOT b, NEAR(a b, 10).

Options:
  -E               the pattern is a regular expression, not words (scans text; narrow it with the filters below)
  -i               case-insensitive regex (word search already is)
  -C <N>           show N turns before and after each hit, from the same session
  -l               list matching sessions instead of hits
  -c               count matching turns
  -m <N>           at most N hits (default 20)
  --agent <name>   one agent's sessions (e.g. antigravity)  --session <id>  one session (a prefix is enough)
  --role <role>    user | assistant | thinking | tool_use | tool_result | system
  --tool <name>    Bash, Edit, Read, Write, run_command, ... (tool_use and tool_result turns)
  --cwd <text>     sessions whose working folder contains this text
  --since <time>   at or after;  --until <time>  before
                   a time is 30m, 2h, 3d or '2 hours ago'; today, yesterday; 15:30 or 2026-11-18 15:30 (local);
                   or ISO with Z or an offset. All times shown are local.

Exit 0 when something matched, 1 when nothing did (stderr says whether the words or the filters ruled it out), 2 on an error.
Store: $CTXGREP_DB or ~/.local/share/ctxgrep/ctxgrep.db.
Sources: $CTXGREP_SRC (colon-separated) or ~/.claude/projects and ~/.gemini/antigravity*/brain.
";

// ---------- index ----------

fn prefer_full_transcript(p: PathBuf) -> Option<PathBuf> {
    if p.file_name().is_some_and(|n| n == "transcript.jsonl") {
        let full = p.with_file_name("transcript_full.jsonl");
        if full.exists() { return None; }
    }
    Some(p)
}

fn jsonl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "chunks") { continue; }
            jsonl_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            if let Some(kept) = prefer_full_transcript(p) { out.push(kept); }
        }
    }
}

fn index(c: &Connection, args: &[String]) {
    let mut default_cwd: Option<String> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    let mut after_sep = false;
    while i < args.len() {
        let a = &args[i];
        if !after_sep && a == "--" { after_sep = true; i += 1; continue; }
        if !after_sep && a == "--cwd" {
            let val = args.get(i + 1).unwrap_or_else(|| die("--cwd requires a folder path"));
            default_cwd = Some(val.clone());
            i += 2;
            continue;
        }
        if !after_sep && a.starts_with('-') {
            die(&format!("unknown option {a} for index; see ctxgrep --help"));
        }
        paths.push(PathBuf::from(a));
        i += 1;
    }

    let mut files = Vec::new();
    if paths.is_empty() {
        for dir in src_dirs() { jsonl_files(&dir, &mut files); }
    } else {
        for p in paths {
            if p.is_dir() {
                jsonl_files(&p, &mut files);
            } else if p.file_name().is_some_and(|n| n == "transcript.jsonl") && p.with_file_name("transcript_full.jsonl").exists() {
                files.push(p.with_file_name("transcript_full.jsonl"));
            } else {
                files.push(p);
            }
        }
    }

    let (mut n_files, mut n_spans) = (0, 0usize);
    let started = std::time::Instant::now();
    for (i, f) in files.iter().enumerate() {
        match index_file(c, f, default_cwd.as_deref()) {
            Ok(0) => {},
            Ok(n) => {
                n_files += 1;
                n_spans += n;
                // A first index of a long history takes many minutes; say it is moving, and that a stop loses nothing.
                if n_files % 250 == 0 && (i + 1) < files.len() {
                    eprintln!("ctxgrep: {} of {} files read, {n_spans} spans so far ({}s; safe to stop: the next run carries on)", i + 1, files.len(), started.elapsed().as_secs());
                }
            }
            Err(e) => eprintln!("ctxgrep: {}: {e}", f.display()),
        }
    }
    println!("indexed {n_spans} spans from {n_files} changed files ({} files seen)", files.len());
}

fn index_file(c: &Connection, f: &Path, default_cwd: Option<&str>) -> Result<usize, String> {
    let key = f.to_string_lossy().to_string();
    let len = std::fs::metadata(f).map_err(|e| e.to_string())?.len();
    let (from, mut line_no): (u64, i64) = c
        .query_row("select bytes_read, lines from offsets where file=?", [&key], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))
        .optional().map_err(|e| e.to_string())?.unwrap_or((0, 0));
    if len <= from { return Ok(0) }
    let mut fh = std::fs::File::open(f).map_err(|e| e.to_string())?;
    fh.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
    let mut rd = BufReader::new(fh.take(len - from));
    let tx = c.unchecked_transaction().map_err(|e| e.to_string())?;
    let (mut read, mut n) = (from, 0usize);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let got = rd.read_until(b'\n', &mut buf).map_err(|e| e.to_string())?;
        if got == 0 || buf.last() != Some(&b'\n') { break } // a half-written last line waits for the next run
        read += got as u64;
        line_no += 1;
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) { n += take_line(&tx, f, line_no, &v, default_cwd)? }
    }
    tx.execute("insert into offsets(file, bytes_read, lines) values(?,?,?) on conflict(file) do update set bytes_read=excluded.bytes_read, lines=excluded.lines",
        params![key, read as i64, line_no]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).map(str::to_string) }

fn clip(t: String) -> (String, i64) {
    let b = t.len() as i64;
    if t.len() <= MAX_TEXT { return (t, b) }
    let mut cut = MAX_TEXT;
    while !t.is_char_boundary(cut) { cut -= 1 }
    (format!("{}\n[trace: cut at {MAX_TEXT} of {b} bytes]", &t[..cut]), b)
}

fn content_text(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn agy_session_id(f: &Path) -> String {
    let comps: Vec<Component<'_>> = f.components().collect();
    for i in 1..comps.len() {
        if let Component::Normal(name) = comps[i] {
            if name == ".system_generated" {
                if let Component::Normal(prev) = comps[i - 1] {
                    return prev.to_string_lossy().into_owned();
                }
            }
        }
    }
    f.file_stem().and_then(|x| x.to_str()).unwrap_or("unknown").to_string()
}

fn upsert_session(c: &Connection, sid: &str, f: &Path, ts: Option<&str>) -> Result<(), String> {
    c.execute("insert into sessions(session_id, file, started_at, ended_at) values(?1,?2,?3,?3) on conflict(session_id) do nothing",
        params![sid, f.to_string_lossy(), ts]).map_err(|e| e.to_string())?;
    if let Some(t) = ts {
        c.execute("update sessions set started_at=coalesce(min(started_at,?2),?2), ended_at=coalesce(max(ended_at,?2),?2) where session_id=?1",
            params![sid, t]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn put_span(c: &Connection, sid: &str, ts: Option<&str>, turn: i64, uuid: Option<&str>, parent: Option<&str>,
    role: &str, tool: Option<String>, use_id: Option<String>, text: String) -> Result<usize, String> {
    if text.trim().is_empty() { return Ok(0) }
    let (text, bytes) = clip(text);
    c.execute("insert into spans(session_id, ts, turn, uuid, parent_uuid, role, tool, use_id, text, bytes) values(?,?,?,?,?,?,?,?,?,?)",
        params![sid, ts, turn, uuid, parent, role, tool, use_id, text, bytes]).map_err(|e| e.to_string())?;
    Ok(1)
}

fn take_line(c: &Connection, f: &Path, line_no: i64, v: &Value, default_cwd: Option<&str>) -> Result<usize, String> {
    if let Some(sid) = s(v, "sessionId") {
        let ty = s(v, "type").unwrap_or_default();
        let ts = s(v, "timestamp");
        upsert_session(c, &sid, f, ts.as_deref())?;
        if ty == "agent-name" {
            if let Some(a) = s(v, "agentName") { c.execute("update sessions set agent=? where session_id=?", params![a, sid]).map_err(|e| e.to_string())?; }
            return Ok(0);
        }
        if let Some(cwd) = s(v, "cwd").or_else(|| default_cwd.map(str::to_string)) {
            c.execute("update sessions set cwd=coalesce(cwd,?) where session_id=?", params![cwd, sid]).map_err(|e| e.to_string())?;
        }
        let msg = v.get("message");
        if ty == "assistant" {
            if let Some(m) = msg.and_then(|m| s(m, "model")) { c.execute("update sessions set model=? where session_id=?", params![m, sid]).map_err(|e| e.to_string())?; }
        }
        let (uuid, parent) = (s(v, "uuid"), s(v, "parentUuid"));
        let put = |role: &str, tool: Option<String>, use_id: Option<String>, text: String| {
            put_span(c, &sid, ts.as_deref(), line_no, uuid.as_deref(), parent.as_deref(), role, tool, use_id, text)
        };
        let mut n = 0;
        match ty.as_str() {
            "user" => match msg.and_then(|m| m.get("content")) {
                Some(Value::Array(parts)) => for p in parts {
                    if s(p, "type").as_deref() == Some("tool_result") {
                        let id = s(p, "tool_use_id");
                        let tool: Option<String> = id.as_ref().and_then(|i| c.query_row(
                            "select tool from spans where use_id=? and role='tool_use' limit 1", [i], |r| r.get(0)).optional().ok().flatten());
                        n += put("tool_result", tool, id, content_text(p.get("content").unwrap_or(&Value::Null)))?;
                    } else if let Some(t) = p.get("text").and_then(Value::as_str) { n += put("user", None, None, t.to_string())? }
                },
                Some(other) => n += put("user", None, None, content_text(other))?,
                None => {}
            },
            "assistant" => match msg.and_then(|m| m.get("content")) {
                Some(Value::Array(parts)) => for p in parts {
                    match s(p, "type").as_deref() {
                        Some("text") => n += put("assistant", None, None, s(p, "text").unwrap_or_default())?,
                        Some("thinking") => n += put("thinking", None, None, s(p, "thinking").unwrap_or_default())?,
                        Some("tool_use") => n += put("tool_use", s(p, "name"), s(p, "id"), p.get("input").map(Value::to_string).unwrap_or_default())?,
                        _ => {}
                    }
                },
                Some(Value::String(t)) => n += put("assistant", None, None, t.clone())?,
                _ => {}
            },
            "system" => n += put("system", None, None, s(v, "content").unwrap_or_default())?,
            _ => {}
        }
        return Ok(n);
    }

    let Some(step_index) = v.get("step_index") else { return Ok(0) };
    let sid = agy_session_id(f);
    let ts = s(v, "created_at");
    let turn = step_index.as_i64().unwrap_or(line_no);
    upsert_session(c, &sid, f, ts.as_deref())?;
    c.execute("update sessions set agent=coalesce(agent, 'antigravity') where session_id=?", [&sid]).map_err(|e| e.to_string())?;
    if let Some(cwd) = default_cwd {
        c.execute("update sessions set cwd=coalesce(cwd,?) where session_id=?", params![cwd, sid]).map_err(|e| e.to_string())?;
    }
    let put = |role: &str, tool: Option<String>, text: String| {
        put_span(c, &sid, ts.as_deref(), turn, None, None, role, tool, None, text)
    };
    let mut n = 0;
    match s(v, "type").as_deref() {
        Some("USER_INPUT") => n += put("user", None, s(v, "content").unwrap_or_default())?,
        Some("PLANNER_RESPONSE") => {
            if let Some(m) = s(v, "model").filter(|m| !m.is_empty()) {
                c.execute("update sessions set model=? where session_id=?", params![m, sid]).map_err(|e| e.to_string())?;
            }
            if let Some(th) = s(v, "thinking") { n += put("thinking", None, th)?; }
            if let Some(ct) = s(v, "content") { n += put("assistant", None, ct)?; }
            if let Some(calls) = v.get("tool_calls").and_then(Value::as_array) {
                for tc in calls {
                    n += put("tool_use", s(tc, "name"), tc.get("args").map(Value::to_string).unwrap_or_default())?;
                }
            }
        }
        Some("GENERIC") => {
            let role = if s(v, "source").as_deref() == Some("MODEL") { "tool_result" } else { "system" };
            n += put(role, None, s(v, "content").unwrap_or_default())?;
        }
        _ => {}
    }
    Ok(n)
}


// ---------- queries ----------

fn ro(case_insensitive: bool) -> Connection {
    let p = db_path();
    if !p.exists() { die(&format!("no store at {}; run `ctxgrep index` first", p.display())) }
    let c = Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap_or_else(|e| die(&e.to_string()));
    c.execute_batch("pragma busy_timeout=5000;").unwrap();
    // regexp(pattern, text): compiled once per statement and cached by SQLite as auxiliary data.
    c.create_scalar_function("regexp", 2, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, move |ctx| {
        let re = ctx.get_or_create_aux(0, |vr| -> Result<regex::Regex, Box<dyn std::error::Error + Send + Sync>> {
            Ok(regex::RegexBuilder::new(vr.as_str()?).case_insensitive(case_insensitive).build()?)
        })?;
        let text = ctx.get_raw(1).as_str().unwrap_or("");
        Ok(re.is_match(text))
    }).unwrap();
    c
}

fn flag(a: &[String], name: &str) -> Option<String> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).cloned()
}

/// A time a person or agent types, as the UTC text the store keeps (2026-11-18T22:00:00.000Z).
fn when(v: &str) -> String {
    let c = Connection::open_in_memory().unwrap();
    let fmt = "%Y-%m-%dT%H:%M:%fZ";
    let (num, unit) = v.split_at(v.len().saturating_sub(1));
    let words: Vec<&str> = v.split_whitespace().collect();
    let unit_secs = |u: &str| match u.trim_end_matches('s') { "m" | "min" | "minute" => Some(60), "h" | "hour" => Some(3600), "d" | "day" => Some(86400), _ => None };
    let ago = match (num.parse::<i64>(), unit) {
        (Ok(n), "m") => Some(n * 60), (Ok(n), "h") => Some(n * 3600), (Ok(n), "d") => Some(n * 86400),
        _ => match words.as_slice() {
            [n, u, "ago"] => n.parse::<i64>().ok().zip(unit_secs(u)).map(|(n, s)| n * s),
            ["now"] => Some(0),
            _ => None,
        },
    };
    let day = match v { "today" => Some("0 days"), "yesterday" => Some("-1 days"), "tomorrow" => Some("+1 days"), _ => None };
    let out: Option<String> = if let Some(shift) = day {
        c.query_row("select strftime(?1, date('now','localtime', ?2), 'utc')", params![fmt, shift], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    } else if let Some(secs) = ago {
        c.query_row("select strftime(?1, 'now', ?2)", params![fmt, format!("-{secs} seconds")], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    } else if v.len() <= 5 && v.contains(':') {
        c.query_row("select strftime(?1, date('now','localtime') || ' ' || ?2, 'utc')", params![fmt, v], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    } else if v.ends_with('Z') || v.get(10..).is_some_and(|t| t.contains('+') || t.rfind('-').is_some()) {
        c.query_row("select strftime(?1, ?2)", params![fmt, v], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    } else {
        c.query_row("select strftime(?1, ?2, 'utc')", params![fmt, v.replace('T', " ")], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    };
    out.unwrap_or_else(|| die(&format!("can't read the time '{v}': use 2h, '2 hours ago', today, yesterday, 15:30, 2026-11-18 15:30, or ISO")))
}

fn local(c: &Connection, ts: &str) -> String {
    c.query_row("select strftime('%m-%d %H:%M:%S', ?1, 'localtime')", [ts], |r| r.get(0)).unwrap_or_else(|_| ts.to_string())
}

fn one_line(t: &str, max: usize) -> String {
    let t = t.replace(['\n', '\r', '\t'], " ");
    if t.chars().count() <= max { return t }
    format!("{}…", t.chars().take(max).collect::<String>())
}

/// The part of `text` around its first regex match, so a long tool result shows the line that matched.
fn around(text: &str, re: &regex::Regex, width: usize) -> String {
    match re.find(text) {
        Some(m) => {
            let mut start = m.start().saturating_sub(width / 3);
            while !text.is_char_boundary(start) { start -= 1 }
            let head = if start > 0 { "…" } else { "" };
            format!("{head}{}", one_line(&text[start..], width))
        }
        None => one_line(text, width),
    }
}

struct Hit { id: i64, ts: String, agent: String, sid: String, turn: i64, role: String, tool: Option<String>, text: String }

fn print_hit(c: &Connection, h: &Hit, mark: &str) {
    let who = if h.agent.is_empty() { "-" } else { &h.agent };
    let role = match &h.tool { Some(t) => format!("{}[{t}]", h.role), None => h.role.clone() };
    println!("{mark}{}  {who}  {}:{}  {role}  {}", local(c, &h.ts), &h.sid[..8.min(h.sid.len())], h.turn, h.text);
}

/// Quote punctuated bare words as FTS5 phrases while leaving FTS5 operators (`NEAR(...)`, `"..."`, trailing `*`) intact.
fn fts_query(words: &[String]) -> String {
    let quote_word = |w: &str| {
        if w.is_empty() || w.contains('"') || w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '*') {
            w.to_string()
        } else {
            format!("\"{w}\"")
        }
    };
    let tokens: Vec<String> = words.iter()
        .flat_map(|w| if w.contains('"') { vec![w.clone()] } else { w.split_whitespace().map(String::from).collect() })
        .collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut in_near = false;
    for tok in tokens {
        let mut s = tok.as_str();
        let mut prefix = "";
        if !in_near && s.starts_with("NEAR(") {
            prefix = "NEAR(";
            s = &s[5..];
            in_near = true;
        }
        if in_near {
            let mut suffix = "";
            if let Some(rest) = s.strip_suffix(')') {
                suffix = ")";
                s = rest;
                in_near = false;
            }
            if let Some(rest) = s.strip_suffix(',') {
                out.push(format!("{prefix}{},{suffix}", quote_word(rest)));
            } else {
                out.push(format!("{prefix}{}{suffix}", quote_word(s)));
            }
        } else {
            out.push(quote_word(s));
        }
    }
    out.join(" ")
}

fn search(a: &[String]) {
    let (mut is_regex, mut count, mut ci, mut list) = (false, false, false, false);
    let (mut ctx, mut max) = (0i64, 20i64);
    let (mut agent, mut session_id, mut role, mut tool, mut cwd, mut since, mut until) = (None, None, None, None, None, None, None);
    let mut words = Vec::new();
    let mut i = 0;
    let mut after_sep = false;
    while i < a.len() {
        let cur = &a[i];
        if !after_sep && cur == "--" { after_sep = true; i += 1; continue; }
        if !after_sep {
            let next_val = || a.get(i + 1).cloned().unwrap_or_else(|| die(&format!("{cur} requires a value")));
            match cur.as_str() {
                "-E" => { is_regex = true; i += 1; continue; }
                "-i" => { ci = true; i += 1; continue; }
                "-l" => { list = true; i += 1; continue; }
                "-c" => { count = true; i += 1; continue; }
                "-C" => { ctx = next_val().parse().unwrap_or_else(|_| die("-C takes a number")); i += 2; continue; }
                "-m" => { max = next_val().parse().unwrap_or_else(|_| die("-m takes a number")); i += 2; continue; }
                "--agent" => { agent = Some(next_val()); i += 2; continue; }
                "--session" => { session_id = Some(next_val()); i += 2; continue; }
                "--role" => { role = Some(next_val()); i += 2; continue; }
                "--tool" => { tool = Some(next_val()); i += 2; continue; }
                "--cwd" => { cwd = Some(next_val()); i += 2; continue; }
                "--since" => { since = Some(when(&next_val())); i += 2; continue; }
                "--until" => { until = Some(when(&next_val())); i += 2; continue; }
                _ if cur.starts_with('-') && cur.len() > 1 => die(&format!("unknown option {cur}; see ctxgrep --help")),
                _ => {}
            }
        }
        words.push(cur.clone());
        i += 1;
    }
    let regex = is_regex.then(|| words.join(" "));
    if words.is_empty() { die("give words to search for (or a regex with -E); see ctxgrep --help") }
    let re = regex.as_ref().map(|p| regex::RegexBuilder::new(p).case_insensitive(ci).build().unwrap_or_else(|e| die(&format!("bad regex: {e}"))));

    let c = ro(ci);
    let (from, matcher) = match &regex {
        Some(_) => ("spans s join sessions x using(session_id)", "regexp(?1, s.text)"),
        None => ("spans_fts join spans s on s.id = spans_fts.rowid join sessions x using(session_id)", "spans_fts match ?1"),
    };
    let filters = "(?2 is null or x.agent = ?2) and (?3 is null or s.session_id like ?3 || '%') and (?4 is null or s.role = ?4)
        and (?5 is null or s.tool = ?5) and (?6 is null or x.cwd like '%' || ?6 || '%')
        and (?7 is null or s.ts >= ?7) and (?8 is null or s.ts < ?8)";
    let shown = if regex.is_some() { "s.text" } else { "snippet(spans_fts, 0, '[', ']', '…', 30)" };
    let pattern = regex.clone().unwrap_or_else(|| fts_query(&words));
    let ps = params![pattern, agent, session_id, role, tool, cwd, since, until, max];

    if count {
        let q = format!("select count(*) from {from} where {matcher} and {filters} and ?9 is not null");
        let n: i64 = c.query_row(&q, ps, |r| r.get(0)).unwrap_or_else(|e| die(&e.to_string()));
        println!("{n}");
        if n == 0 { explain(&c, from, matcher, &pattern) }
        std::process::exit(if n > 0 { 0 } else { 1 });
    }
    if list {
        let q = format!("select s.session_id, coalesce(x.agent,''), min(s.ts), max(s.ts), count(*) from {from}
            where {matcher} and {filters} group by s.session_id order by max(s.ts) desc limit ?9");
        let mut st = c.prepare(&q).unwrap_or_else(|e| die(&e.to_string()));
        let mut n = 0;
        let mut rows = st.query(ps).unwrap_or_else(|e| die(&e.to_string()));
        while let Some(r) = rows.next().unwrap_or_else(|e| die(&e.to_string())) {
            let (sid, agent, first, last, hits): (String, String, String, String, i64) = (r.get(0).unwrap(), r.get(1).unwrap(), r.get(2).unwrap(), r.get(3).unwrap(), r.get(4).unwrap());
            println!("{sid}  {}  {} to {}  {hits} hits", if agent.is_empty() { "-" } else { &agent }, local(&c, &first), local(&c, &last));
            n += 1;
        }
        if n == 0 { explain(&c, from, matcher, &pattern) }
        std::process::exit(if n > 0 { 0 } else { 1 });
    }

    let q = format!("select s.id, s.ts, coalesce(x.agent,''), s.session_id, s.turn, s.role, s.tool, {shown} from {from}
        where {matcher} and {filters} order by s.ts desc, s.id desc limit ?9");
    let mut st = c.prepare(&q).unwrap_or_else(|e| die(&e.to_string()));
    let hits: Vec<Hit> = st.query_map(ps, |r| Ok(Hit {
        id: r.get(0)?, ts: r.get::<_, Option<String>>(1)?.unwrap_or_default(), agent: r.get(2)?, sid: r.get(3)?, turn: r.get(4)?,
        role: r.get(5)?, tool: r.get(6)?, text: r.get(7)?,
    })).unwrap_or_else(|e| die(&e.to_string())).filter_map(Result::ok).collect();
    if hits.is_empty() { explain(&c, from, matcher, &pattern); std::process::exit(1) }
    for (k, h) in hits.iter().enumerate() {
        let text = match &re { Some(re) => around(&h.text, re, 220), None => one_line(&h.text, 220) };
        if ctx == 0 { print_hit(&c, &Hit { text, ..clone_hit(h) }, ""); continue }
        if k > 0 { println!("--") }
        let mut st = c.prepare("select s.id, s.ts, coalesce(x.agent,''), s.session_id, s.turn, s.role, s.tool, s.text
            from spans s join sessions x using(session_id) where s.session_id = ?1 and s.turn between ?2 and ?3 order by s.turn, s.id").unwrap();
        let near: Vec<Hit> = st.query_map(params![h.sid, h.turn - ctx, h.turn + ctx], |r| Ok(Hit {
            id: r.get(0)?, ts: r.get::<_, Option<String>>(1)?.unwrap_or_default(), agent: r.get(2)?, sid: r.get(3)?, turn: r.get(4)?,
            role: r.get(5)?, tool: r.get(6)?, text: r.get(7)?,
        })).unwrap().filter_map(Result::ok).collect();
        for n in near {
            let is_hit = n.id == h.id;
            let t = if is_hit { text.clone() } else { one_line(&n.text, 220) };
            print_hit(&c, &Hit { text: t, ..n }, if is_hit { "> " } else { "  " });
        }
    }
}

/// Nothing matched: say on stderr whether the words or the filters ruled everything out.
fn explain(c: &Connection, from: &str, matcher: &str, pattern: &str) {
    let q = format!("select count(*) from {from} where {matcher}");
    match c.query_row(&q, [pattern], |r| r.get::<_, i64>(0)) {
        Ok(0) => eprintln!("ctxgrep: nothing in any session matches '{pattern}', before any filter"),
        Ok(n) => eprintln!("ctxgrep: '{pattern}' matches {n} turns in all; the filters ruled them all out"),
        Err(e) => eprintln!("ctxgrep: {e}"),
    }
}

fn clone_hit(h: &Hit) -> Hit {
    Hit { id: h.id, ts: h.ts.clone(), agent: h.agent.clone(), sid: h.sid.clone(), turn: h.turn, role: h.role.clone(), tool: h.tool.clone(), text: h.text.clone() }
}

fn session(a: &[String]) {
    let Some(who) = a.first() else { die("give a session id or an agent name") };
    let c = ro(false);
    let sid: String = c.query_row(
        "select session_id from sessions where session_id like ?1 || '%' or agent = ?1 order by ended_at desc limit 1",
        [who], |r| r.get(0)).optional().unwrap().unwrap_or_else(|| die(&format!("no session or agent '{who}'")));
    let from: i64 = flag(a, "--from").and_then(|x| x.parse().ok()).unwrap_or(0);
    let to: i64 = flag(a, "--to").and_then(|x| x.parse().ok()).unwrap_or(i64::MAX);
    let talk = a.iter().any(|x| x == "--talk");
    let full = a.iter().any(|x| x == "--full");
    eprintln!("session {sid}");
    let mut st = c.prepare("select s.id, s.ts, coalesce(x.agent,''), s.session_id, s.turn, s.role, s.tool, s.text
        from spans s join sessions x using(session_id)
        where s.session_id = ?1 and s.turn between ?2 and ?3 and (?4 = 0 or s.role in ('user','assistant')) order by s.turn, s.id").unwrap();
    let rows: Vec<Hit> = st.query_map(params![sid, from, to, talk as i64], |r| Ok(Hit {
        id: r.get(0)?, ts: r.get::<_, Option<String>>(1)?.unwrap_or_default(), agent: r.get(2)?, sid: r.get(3)?, turn: r.get(4)?,
        role: r.get(5)?, tool: r.get(6)?, text: r.get(7)?,
    })).unwrap().filter_map(Result::ok).collect();
    for h in rows {
        let t = if full { h.text.clone() } else { one_line(&h.text, 400) };
        print_hit(&c, &Hit { text: t, ..h }, "");
    }
}

/// This process's Claude Code session: walk up the parents to the one with a ~/.claude/sessions/<pid>.json.
fn own_session() -> Option<String> {
    let mut pid = std::process::id();
    for _ in 0..12 {
        if let Ok(t) = std::fs::read_to_string(home().join(format!(".claude/sessions/{pid}.json"))) {
            return serde_json::from_str::<Value>(&t).ok().and_then(|v| s(&v, "sessionId"));
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        pid = stat.rsplit(')').next()?.split_whitespace().nth(1)?.parse().ok()?;
        if pid <= 1 { return None }
    }
    None
}

/// The session before this one, for the same agent: what a fresh context reads first.
fn last(a: &[String]) {
    let c = ro(false);
    let me = own_session();
    let mut pos_agent: Option<String> = None;
    let mut pass = Vec::new();
    let mut i = 0;
    while i < a.len() {
        let cur = &a[i];
        match cur.as_str() {
            "--from" | "--to" => {
                let val = a.get(i + 1).cloned().unwrap_or_else(|| die(&format!("{cur} requires a turn number")));
                pass.push(cur.clone());
                pass.push(val);
                i += 2;
            }
            "--talk" | "--full" => { pass.push(cur.clone()); i += 1; }
            _ if cur.starts_with('-') => die(&format!("unknown option {cur} for last; see ctxgrep --help")),
            _ if pos_agent.is_none() => { pos_agent = Some(cur.clone()); i += 1; }
            _ => die(&format!("unexpected argument {cur} for last; see ctxgrep --help")),
        }
    }
    let agent: Option<String> = pos_agent.or_else(|| me.as_ref().and_then(|m|
        c.query_row("select agent from sessions where session_id = ?", [m], |r| r.get(0)).optional().ok().flatten().flatten()));
    let Some(agent) = agent else { die("no agent name for this session yet; give one: ctxgrep last <agent>") };
    let sid: String = c.query_row(
        "select session_id from sessions where agent = ?1 and session_id != coalesce(?2, '') order by ended_at desc limit 1",
        params![agent, me], |r| r.get(0)).optional().unwrap().unwrap_or_else(|| die(&format!("no earlier session for {agent}")));
    let mut args = vec![sid, "--talk".to_string()];
    args.extend(pass);
    session(&args)
}

fn sql(a: &[String]) {
    let q = a.join(" ");
    if q.trim().is_empty() { die("give a query: ctxgrep sql \"select ...\"") }
    let c = ro(false);
    let mut st = c.prepare(&q).unwrap_or_else(|e| die(&format!("{e}")));
    let cols: Vec<String> = st.column_names().iter().map(|x| x.to_string()).collect();
    println!("{}", cols.join("\t"));
    let mut rows = st.query([]).unwrap_or_else(|e| die(&format!("{e}")));
    while let Some(r) = rows.next().unwrap_or_else(|e| die(&format!("{e}"))) {
        let vals: Vec<String> = (0..cols.len()).map(|i| match r.get_ref(i).unwrap() {
            rusqlite::types::ValueRef::Null => String::new(),
            rusqlite::types::ValueRef::Integer(x) => x.to_string(),
            rusqlite::types::ValueRef::Real(x) => x.to_string(),
            rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).replace(['\n', '\t'], " "),
            rusqlite::types::ValueRef::Blob(b) => format!("<{} bytes>", b.len()),
        }).collect();
        println!("{}", vals.join("\t"));
    }
}
