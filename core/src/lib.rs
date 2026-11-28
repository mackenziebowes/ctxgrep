//! ctxgrep: grep over every Claude Code session on this machine. One SQLite store (spans + FTS5) built from the raw
//! transcripts in ~/.claude/projects, which stay the source of truth; `ctxgrep rebuild` makes the store again from them.
//! The logic lives here (ctxgrep-core); the `ctxgrep` leaf crate only calls [`run`].
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

mod index; mod read; mod search; mod show;
use index::*; use read::*; use search::*; use show::*;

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

pub(crate) fn home() -> PathBuf { PathBuf::from(std::env::var("HOME").expect("HOME is not set")) }
pub(crate) fn db_path() -> PathBuf {
    std::env::var("CTXGREP_DB").map(PathBuf::from).unwrap_or_else(|_| home().join(".local/share/ctxgrep/ctxgrep.db"))
}
pub(crate) fn src_dir() -> PathBuf {
    std::env::var("CTXGREP_SRC").map(PathBuf::from).unwrap_or_else(|_| home().join(".claude/projects"))
}

/// Open the store for writing, making its folder and tables if needed; the error says which step failed.
pub(crate) fn try_open() -> Result<Connection, String> {
    let p = db_path();
    let dir = p.parent().ok_or_else(|| format!("{} has no folder", p.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("make folder {}: {e}", dir.display()))?;
    let c = Connection::open(&p).map_err(|e| format!("open {}: {e}", p.display()))?;
    c.execute_batch("pragma journal_mode=wal; pragma synchronous=normal; pragma busy_timeout=5000;").map_err(|e| format!("set up {}: {e}", p.display()))?;
    c.execute_batch(SCHEMA).map_err(|e| format!("write {}: {e}", p.display()))?;
    Ok(c)
}

pub(crate) fn open() -> Connection { try_open().unwrap_or_else(|e| die(&e)) }

/// `ctxgrep doctor`: one line per check, `ok` or what to fix; exit 1 if any check fails.
pub(crate) fn doctor() -> ! {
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

    // 2. the source folder exists and has transcripts
    let src = src_dir();
    if !src.is_dir() {
        line(false, "source", format!("{} is not a folder; run Claude Code once so it exists, or set CTXGREP_SRC to the folder that holds your .jsonl transcripts", src.display()));
    } else {
        let mut files = Vec::new();
        jsonl_files(&src, &mut files);
        if files.is_empty() {
            line(false, "source", format!("{} has no .jsonl transcripts; have a Claude Code conversation first, or point CTXGREP_SRC at the right folder", src.display()));
        } else {
            line(true, "source", format!("{} has {} transcript files", src.display(), files.len()));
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

pub(crate) fn die(msg: &str) -> ! { eprintln!("ctxgrep: {msg}"); std::process::exit(2) }

/// The command line: everything `ctxgrep <args>` does.
pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") | Some("help") => print!("{HELP}"),
        Some("-V") | Some("--version") | Some("version") => println!("ctxgrep {}", env!("CARGO_PKG_VERSION")),
        Some("doctor") => doctor(),
        Some("index") => index(&open()),
        Some("rebuild") => {
            let p = db_path();
            for f in [p.clone(), p.with_extension("db-wal"), p.with_extension("db-shm")] { let _ = std::fs::remove_file(f); }
            index(&open())
        }
        Some("sql") => sql(&args[1..]),
        Some("session") => session(&args[1..]),
        Some("last") => last(&args[1..]),
        _ => search(&args),
    }
}

const HELP: &str = "ctxgrep: grep over every Claude Code session on this machine (all agents, tool output included)

  ctxgrep [options] <words>        search; newest first, one hit per line:
                                   <local time>  <agent>  <session>:<turn>  <role>[tool]  <text>
  ctxgrep last [agent]             your previous session's talk, in order: the first call after a clear
  ctxgrep session <session|agent> [--from TURN] [--to TURN] [--talk]
                                   read one session in order; an agent name means its newest session
  ctxgrep sql \"<select ...>\"       read-only SQL over sessions and spans (tab-separated out)
  ctxgrep index | rebuild          read what is new in ~/.claude/projects | drop the store and read it all
  ctxgrep doctor                   check the install: one line per check, exit 1 if any fails

Words use full-text syntax: juniper desk (both), \"exact phrase\", juni*, a OR b, a NOT b, NEAR(a b, 10).

Options:
  -E               the pattern is a regular expression, not words (scans text; narrow it with the filters below)
  -i               case-insensitive regex (word search already is)
  -C <N>           show N turns before and after each hit, from the same session
  -l               list matching sessions instead of hits
  -c               count matching turns
  -m <N>           at most N hits (default 20)
  --agent <name>   one agent's sessions          --session <id>   one session (a prefix is enough)
  --role <role>    user | assistant | tool_use | tool_result | system
  --tool <name>    Bash, Edit, Read, Write, ... (tool_use and tool_result turns)
  --cwd <text>     sessions whose working folder contains this text
  --since <time>   at or after;  --until <time>  before
                   a time is 30m, 2h, 3d or '2 hours ago'; today, yesterday; 15:30 or 2026-11-18 15:30 (local);
                   or ISO with Z or an offset. All times shown are local.

Exit 0 when something matched, 1 when nothing did (stderr says whether the words or the filters ruled it out), 2 on an error.
Store: $CTXGREP_DB or ~/.local/share/ctxgrep/ctxgrep.db.  Source: $CTXGREP_SRC or ~/.claude/projects.
";
