//! What the queries share: the read-only store, flags, times, and how a hit is printed.
use crate::*;

pub(crate) fn ro(case_insensitive: bool) -> Connection {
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

pub(crate) fn flag(a: &[String], name: &str) -> Option<String> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).cloned()
}

/// A time a person or agent types, as the UTC text the store keeps (2026-11-18T22:00:00.000Z).
pub(crate) fn when(v: &str) -> String {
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

pub(crate) fn local(ts: &str) -> String {
    let c = Connection::open_in_memory().unwrap();
    c.query_row("select strftime('%m-%d %H:%M:%S', ?1, 'localtime')", [ts], |r| r.get(0)).unwrap_or_else(|_| ts.to_string())
}

pub(crate) fn one_line(t: &str, max: usize) -> String {
    let t = t.replace(['\n', '\r', '\t'], " ");
    if t.chars().count() <= max { return t }
    format!("{}…", t.chars().take(max).collect::<String>())
}

/// The part of `text` around its first regex match, so a long tool result shows the line that matched.
pub(crate) fn around(text: &str, re: &regex::Regex, width: usize) -> String {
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

pub(crate) struct Hit { pub(crate) id: i64, pub(crate) ts: String, pub(crate) agent: String, pub(crate) sid: String, pub(crate) turn: i64, pub(crate) role: String, pub(crate) tool: Option<String>, pub(crate) text: String }

pub(crate) fn print_hit(h: &Hit, mark: &str) {
    let who = if h.agent.is_empty() { "-" } else { &h.agent };
    let role = match &h.tool { Some(t) => format!("{}[{t}]", h.role), None => h.role.clone() };
    println!("{mark}{}  {who}  {}:{}  {role}  {}", local(&h.ts), &h.sid[..8.min(h.sid.len())], h.turn, h.text);
}

pub(crate) fn clone_hit(h: &Hit) -> Hit {
    Hit { id: h.id, ts: h.ts.clone(), agent: h.agent.clone(), sid: h.sid.clone(), turn: h.turn, role: h.role.clone(), tool: h.tool.clone(), text: h.text.clone() }
}
