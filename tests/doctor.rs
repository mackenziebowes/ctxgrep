//! `ctxgrep doctor` and the install path, run against the built binary with a made-up transcript folder.
use std::path::PathBuf;
use std::process::{Command, Output};

/// A fresh, empty folder under target/tmp (never /tmp).
fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ctxgrep(src: &PathBuf, db: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ctxgrep")).args(args).env("CTXGREP_SRC", src).env("CTXGREP_DB", db).output().unwrap()
}

fn text(o: &Output) -> String { String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr) }

const SESSION: &str = r#"{"type":"user","sessionId":"aaaaaaaa-1111","timestamp":"2026-11-10T15:00:00.000Z","cwd":"/work/shop","uuid":"u1","message":{"role":"user","content":"why did the checkout page return a 500 after the juniper upgrade?"}}
{"type":"assistant","sessionId":"aaaaaaaa-1111","timestamp":"2026-11-10T15:00:30.000Z","uuid":"u2","message":{"role":"assistant","model":"m","content":[{"type":"text","text":"The juniper-session cookie was renamed in 4.2, so the old name no longer matches."}]}}
"#;

fn with_transcript(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    let src = root.join("projects/-work-shop");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("aaaaaaaa-1111.jsonl"), SESSION).unwrap();
    (root.join("projects"), root.join("store/ctxgrep.db"))
}

#[test]
fn doctor_is_clean_after_an_index() {
    let (src, db) = with_transcript("doctor-ok");
    assert!(ctxgrep(&src, &db, &["index"]).status.success());
    let o = ctxgrep(&src, &db, &["doctor"]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert_eq!(t.lines().count(), 4, "one line per check: {t}");
    assert!(t.lines().all(|l| l.starts_with("ok")), "{t}");
}

#[test]
fn doctor_says_to_index_when_the_store_is_empty() {
    let (src, db) = with_transcript("doctor-empty");
    let o = ctxgrep(&src, &db, &["doctor"]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("FAIL  index") && t.contains("ctxgrep index"), "{t}");
    assert!(t.contains("ok    source"), "{t}");
}

#[test]
fn doctor_fails_on_a_missing_source_folder() {
    let root = scratch("doctor-nosrc");
    let o = ctxgrep(&root.join("nope"), &root.join("store/ctxgrep.db"), &["doctor"]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("FAIL  source") && t.contains("CTXGREP_SRC"), "{t}");
}

#[test]
fn doctor_fails_on_a_source_folder_with_no_transcripts() {
    let root = scratch("doctor-notranscripts");
    let src = root.join("projects");
    std::fs::create_dir_all(&src).unwrap();
    let o = ctxgrep(&src, &root.join("store/ctxgrep.db"), &["doctor"]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("FAIL  source") && t.contains("no .jsonl"), "{t}");
}

#[test]
fn doctor_fails_when_the_store_cannot_be_written() {
    let (src, _) = with_transcript("doctor-readonly");
    // A file where the store's folder should be: creating the folder fails, whoever runs the test.
    let blocker = src.parent().unwrap().join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let o = ctxgrep(&src, &blocker.join("ctxgrep.db"), &["doctor"]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("FAIL  store") && t.contains("CTXGREP_DB"), "{t}");
}

#[test]
fn search_finds_the_made_up_session() {
    let (src, db) = with_transcript("search");
    assert!(ctxgrep(&src, &db, &["index"]).status.success());
    let o = ctxgrep(&src, &db, &["juniper"]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(t.contains("aaaaaaaa:") && t.contains("[juniper]"), "{t}");
}

#[test]
fn version_runs() {
    let (src, db) = with_transcript("version");
    let o = ctxgrep(&src, &db, &["--version"]);
    assert!(o.status.success() && text(&o).starts_with("ctxgrep "), "{}", text(&o));
}

#[test]
fn claude_thinking_blocks_are_indexed() {
    let root = scratch("claude-thinking");
    let src = root.join("projects/-work-shop");
    std::fs::create_dir_all(&src).unwrap();
    let session = concat!(
        r#"{"type":"user","sessionId":"bbbbbbbb-1111","timestamp":"2026-11-10T15:00:00.000Z","cwd":"/work/shop","uuid":"u1","message":{"role":"user","content":"check thinking"}}"#, "\n",
        r#"{"type":"assistant","sessionId":"bbbbbbbb-1111","timestamp":"2026-11-10T15:00:30.000Z","uuid":"u2","message":{"role":"assistant","model":"claude-opus","content":[{"type":"thinking","thinking":"secret reasoning about xylophone"},{"type":"text","text":"Done."}]}}"#, "\n",
    );
    std::fs::write(src.join("bbbbbbbb-1111.jsonl"), session).unwrap();
    let db = root.join("store/ctxgrep.db");
    assert!(ctxgrep(&root.join("projects"), &db, &["index"]).status.success());

    let o = ctxgrep(&root.join("projects"), &db, &["--role", "thinking", "xylophone"]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(t.contains("bbbbbbbb:") && t.contains("thinking") && t.contains("[xylophone]"), "{t}");
}

#[test]
fn antigravity_transcripts_are_indexed_without_duplicates() {
    let root = scratch("antigravity");
    let logs = root.join("brain/11112222-3333-4444-5555-666677778888/.system_generated/logs");
    let chunks = logs.join("chunks");
    std::fs::create_dir_all(&chunks).unwrap();

    let full = concat!(
        r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-12-02T16:58:15Z","content":"investigate pomegranate parser"}"#, "\n",
        r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-02T16:58:20Z","model":"gemini-4-neon-medium","thinking":"pondering marzipan edge case","content":"Checking files now.","tool_calls":[{"name":"run_command","args":{"CommandLine":"ls -la"}}]}"#, "\n",
        r#"{"step_index":2,"source":"MODEL","type":"GENERIC","created_at":"2026-12-02T16:58:25Z","content":"Command exited with code 0: cardamom"}"#, "\n",
    );
    std::fs::write(logs.join("transcript_full.jsonl"), full).unwrap();
    // Sibling compact transcript.jsonl and chunks/*.jsonl must be skipped.
    std::fs::write(logs.join("transcript.jsonl"), full).unwrap();
    std::fs::write(chunks.join("chunk_0.jsonl"), full).unwrap();

    let src = root.join("brain");
    let db = root.join("store/ctxgrep.db");
    let idx = ctxgrep(&src, &db, &["index"]);
    let idx_out = text(&idx);
    assert!(idx.status.success(), "{idx_out}");
    assert!(idx_out.contains("from 1 changed files (1 files seen)"), "{idx_out}");

    // Thinking block is indexed under agent=antigravity
    let o = ctxgrep(&src, &db, &["--agent", "antigravity", "--role", "thinking", "marzipan"]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(t.contains("11112222:1") && t.contains("antigravity") && t.contains("[marzipan]"), "{t}");

    // User, tool_use, and tool_result are indexed cleanly
    let o_count = ctxgrep(&src, &db, &["-c", "pomegranate"]);
    assert_eq!(text(&o_count).trim(), "1");
    let o_tool = ctxgrep(&src, &db, &["--tool", "run_command", "ls"]);
    assert!(o_tool.status.success(), "{}", text(&o_tool));
    let o_res = ctxgrep(&src, &db, &["--role", "tool_result", "cardamom"]);
    assert!(o_res.status.success(), "{}", text(&o_res));
}

#[test]
fn targeted_index_with_cwd_and_session_full() {
    let root = scratch("targeted-full");
    let logs = root.join("brain/ccccdddd-1111/.system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let long_prompt = format!("{} TAILMARKER", "x".repeat(500));
    let full = format!(
        "{{\"step_index\":0,\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-02T17:00:00Z\",\"content\":\"{}\"}}\n",
        long_prompt
    );
    let full_path = logs.join("transcript_full.jsonl");
    std::fs::write(&full_path, full).unwrap();
    std::fs::write(logs.join("transcript.jsonl"), "{}\n").unwrap();

    let src = root.join("brain");
    let db = root.join("store/ctxgrep.db");
    // Pass transcript.jsonl explicitly; ctxgrep should upgrade to transcript_full.jsonl and store cwd.
    let compact_path = logs.join("transcript.jsonl");
    let idx = ctxgrep(&src, &db, &["index", "--cwd", "/work/agy-app", compact_path.to_str().unwrap()]);
    assert!(idx.status.success(), "{}", text(&idx));

    let found = ctxgrep(&src, &db, &["--cwd", "agy-app", "TAILMARKER"]);
    assert!(found.status.success(), "{}", text(&found));

    let truncated = ctxgrep(&src, &db, &["session", "ccccdddd"]);
    assert!(truncated.status.success());
    assert!(!text(&truncated).contains("TAILMARKER"), "default session output should truncate at 400 chars");

    let full_out = ctxgrep(&src, &db, &["session", "ccccdddd", "--full"]);
    assert!(full_out.status.success(), "{}", text(&full_out));
    assert!(text(&full_out).contains("TAILMARKER"), "--full should keep full message text");
}

#[test]
fn unknown_long_flag_errors_and_near_works() {
    let (src, db) = with_transcript("flags-near");
    assert!(ctxgrep(&src, &db, &["index"]).status.success());

    let bad = ctxgrep(&src, &db, &["--bogus-flag", "juniper"]);
    assert_eq!(bad.status.code(), Some(2), "{}", text(&bad));

    let near = ctxgrep(&src, &db, &["NEAR(checkout juniper, 15)"]);
    let t = text(&near);
    assert!(near.status.success(), "{t}");
    assert!(t.contains("aaaaaaaa:"), "{t}");
}
