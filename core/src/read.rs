//! Reading one session in order: `session`, `last` and `sql`.
use crate::*;

pub(crate) fn session(a: &[String]) {
    let Some(who) = a.first() else { die("give a session id or an agent name") };
    let c = ro(false);
    let sid: String = c.query_row(
        "select session_id from sessions where session_id like ?1 || '%' or agent = ?1 order by ended_at desc limit 1",
        [who], |r| r.get(0)).optional().unwrap().unwrap_or_else(|| die(&format!("no session or agent '{who}'")));
    let from: i64 = flag(a, "--from").and_then(|x| x.parse().ok()).unwrap_or(0);
    let to: i64 = flag(a, "--to").and_then(|x| x.parse().ok()).unwrap_or(i64::MAX);
    let talk = a.iter().any(|x| x == "--talk");
    eprintln!("session {sid}");
    let mut st = c.prepare("select s.id, s.ts, coalesce(x.agent,''), s.session_id, s.turn, s.role, s.tool, s.text
        from spans s join sessions x using(session_id)
        where s.session_id = ?1 and s.turn between ?2 and ?3 and (?4 = 0 or s.role in ('user','assistant')) order by s.turn, s.id").unwrap();
    let rows: Vec<Hit> = st.query_map(params![sid, from, to, talk as i64], |r| Ok(Hit {
        id: r.get(0)?, ts: r.get::<_, Option<String>>(1)?.unwrap_or_default(), agent: r.get(2)?, sid: r.get(3)?, turn: r.get(4)?,
        role: r.get(5)?, tool: r.get(6)?, text: r.get(7)?,
    })).unwrap().filter_map(Result::ok).collect();
    for h in rows { let t = one_line(&h.text, 400); print_hit(&Hit { text: t, ..h }, "") }
}

/// This process's Claude Code session: walk up the parents to the one with a ~/.claude/sessions/<pid>.json.
pub(crate) fn own_session() -> Option<String> {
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
pub(crate) fn last(a: &[String]) {
    let c = ro(false);
    let me = own_session();
    let agent: Option<String> = a.iter().find(|x| !x.starts_with('-')).cloned().or_else(|| me.as_ref().and_then(|m|
        c.query_row("select agent from sessions where session_id = ?", [m], |r| r.get(0)).optional().ok().flatten().flatten()));
    let Some(agent) = agent else { die("no agent name for this session yet; give one: ctxgrep last <agent>") };
    let sid: String = c.query_row(
        "select session_id from sessions where agent = ?1 and session_id != coalesce(?2, '') order by ended_at desc limit 1",
        params![agent, me], |r| r.get(0)).optional().unwrap().unwrap_or_else(|| die(&format!("no earlier session for {agent}")));
    let mut args = vec![sid, "--talk".to_string()];
    args.extend(a.iter().filter(|x| x.starts_with('-') || x.parse::<i64>().is_ok()).cloned());
    session(&args)
}

pub(crate) fn sql(a: &[String]) {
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
