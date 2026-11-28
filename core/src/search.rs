//! Search: words (FTS5) or a regex, with filters, counts, session lists and context.
use crate::*;

pub(crate) fn search(a: &[String]) {
    let valued = ["-C", "-m", "--agent", "--session", "--role", "--tool", "--cwd", "--since", "--until"];
    let switches = ["-E", "-i", "-l", "-c"];
    let mut words = Vec::new();
    let mut i = 0;
    while i < a.len() {
        if valued.contains(&a[i].as_str()) { i += 2 }
        else if switches.contains(&a[i].as_str()) { i += 1 }
        else if a[i].starts_with('-') && a[i].len() > 1 && !a[i].starts_with("--") && a[i].chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic()) {
            die(&format!("unknown option {}; see ctxgrep --help", a[i]))
        } else { words.push(a[i].clone()); i += 1 }
    }
    let regex = a.iter().any(|x| x == "-E").then(|| words.join(" "));
    let count = a.iter().any(|x| x == "-c");
    let ci = a.iter().any(|x| x == "-i");
    let list = a.iter().any(|x| x == "-l");
    let ctx: i64 = flag(a, "-C").map(|x| x.parse().unwrap_or_else(|_| die("-C takes a number"))).unwrap_or(0);
    let max: i64 = flag(a, "-m").map(|x| x.parse().unwrap_or_else(|_| die("-m takes a number"))).unwrap_or(20);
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
    // A bare word with punctuation (install-walk, foo.rs, a/b) is an FTS5 syntax error or a column filter, so quote it as a phrase.
    // Words already in FTS syntax (quoted, OR/AND/NOT/NEAR, a trailing *) pass through unchanged.
    let fts_word = |w: &String| if w.contains('"') || w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '*') { w.clone() } else { format!("\"{w}\"") };
    let pattern = regex.clone().unwrap_or_else(|| words.iter().flat_map(|w| if w.contains('"') { vec![w.clone()] } else { w.split_whitespace().map(String::from).collect() }).map(|w| fts_word(&w)).collect::<Vec<_>>().join(" "));
    let ps = params![pattern, flag(a, "--agent"), flag(a, "--session"), flag(a, "--role"), flag(a, "--tool"), flag(a, "--cwd"),
        flag(a, "--since").map(|v| when(&v)), flag(a, "--until").map(|v| when(&v)), max];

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
            println!("{sid}  {}  {} to {}  {hits} hits", if agent.is_empty() { "-" } else { &agent }, local(&first), local(&last));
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
        if ctx == 0 { print_hit(&Hit { text, ..clone_hit(h) }, ""); continue }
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
            print_hit(&Hit { text: t, ..n }, if is_hit { "> " } else { "  " });
        }
    }
}

/// Nothing matched: say on stderr whether the words or the filters ruled everything out.
pub(crate) fn explain(c: &Connection, from: &str, matcher: &str, pattern: &str) {
    let q = format!("select count(*) from {from} where {matcher}");
    match c.query_row(&q, [pattern], |r| r.get::<_, i64>(0)) {
        Ok(0) => eprintln!("ctxgrep: nothing in any session matches '{pattern}', before any filter"),
        Ok(n) => eprintln!("ctxgrep: '{pattern}' matches {n} turns in all; the filters ruled them all out"),
        Err(e) => eprintln!("ctxgrep: {e}"),
    }
}
