//! Reading transcripts into the store: `ctxgrep index` and `rebuild`.
use crate::*;

pub(crate) fn jsonl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() { jsonl_files(&p, out) } else if p.extension().is_some_and(|x| x == "jsonl") { out.push(p) }
    }
}

pub(crate) fn index(c: &Connection) {
    let mut files = Vec::new();
    jsonl_files(&src_dir(), &mut files);
    let (mut n_files, mut n_spans) = (0, 0usize);
    let started = std::time::Instant::now();
    for (i, f) in files.iter().enumerate() {
        match index_file(c, f) { Ok(0) => {}, Ok(n) => { n_files += 1; n_spans += n } Err(e) => eprintln!("ctxgrep: {}: {e}", f.display()) }
        // A first index of a long history takes many minutes; say it is moving, and that a stop loses nothing.
        if n_files > 0 && n_files % 250 == 0 && (i + 1) < files.len() {
            eprintln!("ctxgrep: {} of {} files read, {n_spans} spans so far ({}s; safe to stop: the next run carries on)", i + 1, files.len(), started.elapsed().as_secs());
        }
    }
    println!("indexed {n_spans} spans from {n_files} changed files ({} files seen)", files.len());
}

pub(crate) fn index_file(c: &Connection, f: &Path) -> Result<usize, String> {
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
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) { n += take_line(&tx, f, line_no, &v)? }
    }
    tx.execute("insert into offsets(file, bytes_read, lines) values(?,?,?) on conflict(file) do update set bytes_read=excluded.bytes_read, lines=excluded.lines",
        params![key, read as i64, line_no]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

pub(crate) fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).map(str::to_string) }

pub(crate) fn clip(t: String) -> (String, i64) {
    let b = t.len() as i64;
    if t.len() <= MAX_TEXT { return (t, b) }
    let mut cut = MAX_TEXT;
    while !t.is_char_boundary(cut) { cut -= 1 }
    (format!("{}\n[trace: cut at {MAX_TEXT} of {b} bytes]", &t[..cut]), b)
}

pub(crate) fn content_text(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

pub(crate) fn take_line(c: &Connection, f: &Path, turn: i64, v: &Value) -> Result<usize, String> {
    let Some(sid) = s(v, "sessionId") else { return Ok(0) };
    let ty = s(v, "type").unwrap_or_default();
    let ts = s(v, "timestamp");
    c.execute("insert into sessions(session_id, file, started_at, ended_at) values(?1,?2,?3,?3) on conflict(session_id) do nothing",
        params![sid, f.to_string_lossy(), ts]).map_err(|e| e.to_string())?;
    if let Some(t) = &ts {
        c.execute("update sessions set started_at=coalesce(min(started_at,?2),?2), ended_at=coalesce(max(ended_at,?2),?2) where session_id=?1",
            params![sid, t]).map_err(|e| e.to_string())?;
    }
    if ty == "agent-name" {
        if let Some(a) = s(v, "agentName") { c.execute("update sessions set agent=? where session_id=?", params![a, sid]).map_err(|e| e.to_string())?; }
        return Ok(0);
    }
    if let Some(cwd) = s(v, "cwd") { c.execute("update sessions set cwd=coalesce(cwd,?) where session_id=?", params![cwd, sid]).map_err(|e| e.to_string())?; }
    let msg = v.get("message");
    if ty == "assistant" {
        if let Some(m) = msg.and_then(|m| s(m, "model")) { c.execute("update sessions set model=? where session_id=?", params![m, sid]).map_err(|e| e.to_string())?; }
    }
    let (uuid, parent) = (s(v, "uuid"), s(v, "parentUuid"));
    let put = |role: &str, tool: Option<String>, use_id: Option<String>, text: String| -> Result<usize, String> {
        if text.trim().is_empty() { return Ok(0) }
        let (text, bytes) = clip(text);
        c.execute("insert into spans(session_id, ts, turn, uuid, parent_uuid, role, tool, use_id, text, bytes) values(?,?,?,?,?,?,?,?,?,?)",
            params![sid, ts, turn, uuid, parent, role, tool, use_id, text, bytes]).map_err(|e| e.to_string())?;
        Ok(1)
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
        "assistant" => if let Some(Value::Array(parts)) = msg.and_then(|m| m.get("content")) {
            for p in parts {
                match s(p, "type").as_deref() {
                    Some("text") => n += put("assistant", None, None, s(p, "text").unwrap_or_default())?,
                    Some("tool_use") => n += put("tool_use", s(p, "name"), s(p, "id"), p.get("input").map(Value::to_string).unwrap_or_default())?,
                    _ => {} // thinking is left out
                }
            }
        },
        "system" => n += put("system", None, None, s(v, "content").unwrap_or_default())?,
        _ => {}
    }
    Ok(n)
}
