//! Lines of text for a terminal, in its own sixteen colors so they fit any theme.

use orson::types::FileStat;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style { color: u8, bold: bool, dim: bool }
const fn color(color: u8) -> Style { Style { color, bold: false, dim: false } }
pub const PLAIN: Style = color(0);
pub const BOLD: Style = Style { color: 0, bold: true, dim: false };
pub const DIM: Style = Style { color: 0, bold: false, dim: true };
pub const RED: Style = color(31);
pub const GREEN: Style = color(32);
pub const AMBER: Style = color(33);
pub const BLUE: Style = color(34);

#[derive(Clone, Debug, PartialEq)]
pub struct Span(pub String, pub Style);
/// One line, made with `line![DIM "Read", " file.rs"]`.
pub type Line = Vec<Span>;
#[macro_export]
macro_rules! line {
    (@ [$($out:expr,)*]) => { vec![$($out,)*] };
    (@ [$($out:expr,)*] ,) => { vec![$($out,)*] };
    (@ [$($out:expr,)*] BOLD $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::BOLD),] $($rest)*) };
    (@ [$($out:expr,)*] DIM $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::DIM),] $($rest)*) };
    (@ [$($out:expr,)*] RED $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::RED),] $($rest)*) };
    (@ [$($out:expr,)*] GREEN $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::GREEN),] $($rest)*) };
    (@ [$($out:expr,)*] AMBER $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::AMBER),] $($rest)*) };
    (@ [$($out:expr,)*] BLUE $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::BLUE),] $($rest)*) };
    (@ [$($out:expr,)*] $text:expr, $($rest:tt)*) => { $crate::line!(@ [$($out,)* $crate::text::Span($text.to_string(), $crate::text::PLAIN),] $($rest)*) };
    ($($all:tt)*) => { $crate::line!(@ [] $($all)* ,) };
}

/// What an agent or a file says could contain codes that move the cursor, set the title or fill the
/// clipboard. Nothing gets to the terminal without going through here.
fn shown(c: char) -> bool { !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') }
pub fn wide(c: char) -> usize { if c == '\t' { 4 } else if shown(c) { c.width().unwrap_or(0) } else { 0 } }
pub fn width(s: &str) -> usize { s.chars().map(wide).sum() }
pub fn width_of(l: &[Span]) -> usize { l.iter().map(|s| width(&s.0)).sum() }

/// With the codes for its colors, or without if `plain`.
pub fn paint(l: &[Span], plain: bool) -> String {
    let mut out = String::new();
    for Span(text, st) in l {
        let text: String = text.replace('\t', "    ").chars().filter(|c| shown(*c)).collect();
        if plain || *st == PLAIN || text.is_empty() { out += &text; continue; }
        let codes: Vec<String> = [(st.bold, 1), (st.dim, 2), (st.color > 0, st.color)].iter().filter(|x| x.0).map(|x| x.1.to_string()).collect();
        out += &format!("\x1b[{}m{text}\x1b[0m", codes.join(";"));
    }
    out
}
/// Cut to fit, with a mark where something is missing.
pub fn cut(l: &[Span], most: usize) -> Line {
    if width_of(l) <= most { return l.to_vec(); }
    let (mut out, mut left) = (vec![], most.saturating_sub(1));
    for Span(text, st) in l {
        let mut part = String::new();
        for c in text.chars() { if wide(c) > left { out.push(Span(part + "…", *st)); return out; } left -= wide(c); part.push(c); }
        out.push(Span(part, *st));
    }
    out
}
pub fn cut_to(s: &str, most: usize) -> String { cut(&[Span(s.into(), PLAIN)], most).iter().map(|s| s.0.as_str()).collect() }
pub fn pad(s: &str, to: usize) -> String { let s = cut_to(s, to); let n = to - width(&s).min(to); s + &" ".repeat(n) }

/// Break between words, or inside one that's longer than a line. Lines after the first start with `hang` spaces.
pub fn wrap(l: &[Span], most: usize, hang: usize) -> Vec<Line> {
    let most = most.max(hang + 8);
    let all: Vec<(char, Style)> = l.iter().flat_map(|Span(t, s)| t.chars().map(move |c| (c, *s))).collect();
    let (mut out, mut from) = (vec![], 0);
    loop {
        let room = if out.is_empty() { most } else { most - hang };
        let (mut at, mut used, mut space) = (from, 0, None);
        while at < all.len() && used + wide(all[at].0) <= room { if all[at].0 == ' ' && at > from { space = Some(at); } used += wide(all[at].0); at += 1; }
        // A space that would start the next line can be left out.
        let (end, next) = if at == all.len() { (at, at) } else if all[at].0 == ' ' { (at, at + 1) } else { match space { Some(s) if all[from..s].iter().any(|c| c.0 != ' ') => (s, s + 1), _ => (at.max(from + 1), at.max(from + 1)) } };
        let mut line: Line = if out.is_empty() || hang == 0 { vec![] } else { vec![Span(" ".repeat(hang), PLAIN)] };
        for (c, s) in &all[from..end] { match line.last_mut() { Some(Span(t, st)) if st == s => t.push(*c), _ => line.push(Span(c.to_string(), *s)) } }
        out.push(line);
        if next >= all.len() { return out; }
        from = next;
    }
}

/// `code`, **bold** and [links](address) within a line.
fn inline(s: &str, base: Style) -> Line {
    let mut out: Line = vec![];
    let mut put = |t: &str, st: Style| if !t.is_empty() { match out.last_mut() { Some(Span(o, os)) if *os == st => o.push_str(t), _ => out.push(Span(t.into(), st)) } };
    let (mut rest, mut bold) = (s, false);
    loop {
        let now = if bold { Style { bold: true, ..base } } else { base };
        let Some(at) = rest.find(['`', '*', '[', '\\']) else { put(rest, now); return out };
        put(&rest[..at], now);
        let r = &rest[at..];
        if let Some(code) = r.strip_prefix('`') {
            let ticks = 1 + code.bytes().take_while(|b| *b == b'`').count();
            if let Some(end) = r[ticks..].find(&"`".repeat(ticks)) { put(r[ticks..ticks + end].trim(), BLUE); rest = &r[2 * ticks + end..]; continue; }
        } else if let Some(r) = r.strip_prefix("**") {
            if bold || r.contains("**") { bold = !bold; rest = r; continue; }
        } else if let Some((name, to)) = r.strip_prefix('[').and_then(|x| x.split_once("](")) && let Some((to, after)) = to.split_once(')') && !name.contains(['[', '\n']) {
            put(name, now);
            // Links to files say where they go already.
            if to.contains("://") && to != name { put(&format!(" ({to})"), DIM); }
            rest = after; continue;
        } else if r.starts_with('\\') && r[1..].starts_with(|c: char| c.is_ascii_punctuation()) { put(&r[1..2], now); rest = &r[2..]; continue; }
        put(&r[..1], now); rest = &r[1..];
    }
}

/// What agents write is mostly Markdown. Everything is set two columns in.
pub fn markdown(text: &str, cols: usize) -> Vec<Line> {
    let (most, mut out, mut code) = (cols.clamp(20, 104), Vec::<Line>::new(), None::<String>);
    let indented = |mut l: Line, n: usize| { l.insert(0, Span(" ".repeat(n), PLAIN)); l };
    for raw in text.trim_matches('\n').lines() {
        let s = raw.trim_start();
        let deep = (raw.len() - s.len()).min(8);
        if let Some(fence) = &code {
            if s.starts_with(fence.as_str()) && s.trim_end().chars().all(|c| c == '`' || c == '~') { code = None; } else { out.push(vec![Span("    ".into(), PLAIN), Span(raw.trim_end().into(), BLUE)]); }
            continue;
        }
        if s.starts_with("```") || s.starts_with("~~~") { code = Some(s[..3].into()); continue; }
        if s.is_empty() { if out.last().is_some_and(|l| !l.is_empty()) { out.push(vec![]); } continue; }
        if let Some(h) = s.strip_prefix('#') && let h = h.trim_start_matches('#') && h.starts_with(' ') { out.extend(wrap(&indented(inline(h.trim().trim_end_matches('#').trim_end(), BOLD), 2), most, 2)); continue; }
        if s.len() >= 3 && ["---", "***", "___"].iter().any(|r| s.starts_with(r)) && s.chars().all(|c| "-*_ ".contains(c)) { out.push(line!["  ", DIM "─".repeat(24)]); continue; }
        if let Some(q) = s.strip_prefix('>') { for l in wrap(&inline(q.trim(), DIM), most - 4, 0) { let mut l = l; l.insert(0, Span("  │ ".into(), DIM)); out.push(l); } continue; }
        // Tables keep their columns, so they can't be wrapped.
        if s.starts_with('|') { if !s.chars().all(|c| "|-: ".contains(c)) { out.push(indented(inline(s, PLAIN), 2)); } continue; }
        let number = s.bytes().take_while(u8::is_ascii_digit).count();
        let (mark, body) = if ["- ", "* ", "+ "].iter().any(|b| s.starts_with(b)) { ("• ".to_string(), s[2..].trim_start()) }
            else if (1..4).contains(&number) && (s[number..].starts_with(". ") || s[number..].starts_with(") ")) { (s[..number + 2].to_string(), s[number + 2..].trim_start()) }
            else { (String::new(), s) };
        // Text can be two spaces in by accident. Lists are when they're nested.
        let left = 2 + if mark.is_empty() && deep < 2 { 0 } else { deep };
        let hang = left + width(&mark);
        let mut l = inline(body, PLAIN);
        if !mark.is_empty() { l.insert(0, Span(mark, DIM)); }
        out.extend(wrap(&indented(l, left), most, hang));
    }
    while out.last().is_some_and(Vec::is_empty) { out.pop(); }
    out
}

pub fn stat(files: &[FileStat]) -> Line {
    let (a, r) = files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
    let mut l = vec![];
    if a > 0 { l.push(Span(format!("+{a}"), GREEN)); }
    if r > 0 { if a > 0 { l.push(Span(" ".into(), PLAIN)); } l.push(Span(format!("−{r}"), RED)); }
    l
}
/// Changes from Git, with line numbers and without what only Git needs.
pub fn diff(text: &str) -> Vec<Line> {
    let mut files: Vec<(String, u32, u32, Vec<Line>)> = vec![];
    let (mut old, mut new, mut inside) = (0u32, 0u32, false);
    for l in text.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            // Good enough until the lines that name one side each.
            files.push((rest.rsplit(" b/").next().unwrap_or(rest).trim_matches('"').into(), 0, 0, vec![])); inside = false; continue;
        }
        let Some(f) = files.last_mut() else { continue };
        if let Some(h) = l.strip_prefix("@@ ") {
            let start = |mark| h.split(' ').find_map(|p| p.strip_prefix(mark)?.split(',').next()?.parse().ok()).unwrap_or(1);
            (old, new) = (start('-'), start('+'));
            if inside { f.3.push(line![DIM "     ⋮"]); }
            inside = true; continue;
        }
        if !inside {
            if let Some(p) = l.strip_prefix("+++ b/").or_else(|| l.strip_prefix("rename to ")) { f.0 = p.trim_end().trim_matches('"').into(); }
            else if l.starts_with("Binary files") { f.3.push(line![DIM "     Not text, so there’s nothing to show"]); }
            else if l.starts_with("deleted file") { f.3.push(line![DIM "     Deleted"]); }
            continue;
        }
        match l.split_at_checked(1) {
            Some(("+", t)) => { f.1 += 1; f.3.push(line![GREEN format!("{new:>6} + {t}")]); new += 1; }
            Some(("-", t)) => { f.2 += 1; f.3.push(line![RED format!("{old:>6} - {t}")]); old += 1; }
            Some((" ", t)) => { f.3.push(line![DIM format!("{new:>6}"), format!("   {t}")]); old += 1; new += 1; }
            _ => {}
        }
    }
    files.into_iter().enumerate().flat_map(|(i, (path, a, r, lines))| {
        let mut head = line!["  ", BOLD path, "  "];
        head.extend(stat(&[FileStat { path: String::new(), status: String::new(), added: a, removed: r }]));
        (i > 0).then(Vec::new).into_iter().chain([head]).chain(lines)
    }).collect()
}

/// How many tests passed or failed, in the words of the usual test runners.
pub fn tally(text: &str, ok: bool) -> Option<String> {
    let word = if ok { "passed" } else { "failed" };
    let before = |l: &str| { let at = l.find(&format!(" {word}"))?; l[..at].rsplit(|c: char| !c.is_ascii_digit()).next()?.parse::<u32>().ok() };
    let node = |l: &str| l.trim_start_matches(['#', 'ℹ', ' ']).strip_prefix(if ok { "pass " } else { "fail " })?.trim().parse::<u32>().ok();
    // Several suites in a row each have a line. Only a runner's own total is worth repeating.
    text.lines().filter_map(|l| before(l).or_else(|| node(l))).filter(|n| *n > 0).last().map(|n| format!("{n} {word}"))
}
pub fn span(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s < 60 { format!("{s}s") } else if s < 3600 { format!("{}m {:02}s", s / 60, s % 60) } else { format!("{}h {:02}m", s / 3600, s % 3600 / 60) }
}
pub fn ago(ms: i64) -> String { let m = ms.max(0) / 60_000; if m < 1 { "now".into() } else if m < 60 { format!("{m}m") } else if m < 1440 { format!("{}h", m / 60) } else { format!("{}d", m / 1440) } }
pub fn plural(n: usize, what: &str) -> String { format!("{n} {what}{}", if n == 1 { "" } else { "s" }) }
/// A score out of 5, or a dash if there's none.
pub fn meter(score: Option<u8>, to: usize) -> Line {
    let n = score.unwrap_or(0).min(5) as usize;
    let left = to - 5;
    match score { None => vec![Span(pad("-", to), DIM)], Some(_) => vec![Span("■".repeat(n), PLAIN), Span(format!("{}{}", "·".repeat(5 - n), " ".repeat(left)), DIM)] }
}
/// The part of a model's name that tells it apart.
pub fn short(model: &str) -> &str { if model == "default" { "" } else { model.rsplit('/').next().unwrap_or(model) } }

#[cfg(test)]
mod tests {
    use super::*;
    fn text(l: &[Line]) -> Vec<String> { l.iter().map(|l| paint(l, true)).collect() }

    #[test]
    fn nothing_can_send_codes_to_the_terminal() {
        let nasty = "a\x1b]52;c;ZXZpbA==\x07b\x1b[2Jc\r\u{9b}31md\u{202e}e\x08";
        for l in [markdown(nasty, 80), markdown(&format!("```\n{nasty}\n```"), 80), diff(&format!("diff --git a/x b/x\n@@ -1 +1 @@\n+{nasty}"))].concat() {
            assert!(!paint(&l, true).contains(|c: char| c.is_control() || c == '\u{202e}'), "{l:?}");
        }
        assert_eq!(paint(&line![RED "\x1b[0mx"], false), "\x1b[31m[0mx\x1b[0m");
    }
    #[test]
    fn long_lines_break_between_words() {
        assert_eq!(text(&wrap(&line!["one two three four"], 11, 2)), ["one two", "  three", "  four"].map(String::from));
        assert_eq!(text(&wrap(&line!["abcdefghijklmnop"], 10, 0)), ["abcdefghij", "klmnop"].map(String::from));
        assert_eq!(text(&wrap(&line![""], 10, 0)), [""]);
        // Two columns each.
        assert_eq!(text(&wrap(&line!["日本語日本語"], 8, 0)), ["日本語日", "本語"].map(String::from));
    }
    #[test]
    fn markdown_reads_well_without_its_marks() {
        let md = "## Why\n\nEach **retry** made a `key`.\n\n- one\n  - two [docs](https://x.y)\n1. three\n\n```js\nlet a = 1;\n```\n\n> said\n\n2 * 3 * 4, \\*so\\*, [a.rs](src/a.rs)";
        assert_eq!(text(&markdown(md, 80)), ["  Why", "", "  Each retry made a key.", "", "  • one", "    • two docs (https://x.y)", "  1. three", "", "    let a = 1;", "", "  │ said", "", "  2 * 3 * 4, *so*, a.rs"].map(String::from));
        assert_eq!(markdown("**a** `b`", 80), [line!["  ", BOLD "a", " ", BLUE "b"]]);
        assert_eq!(text(&markdown("a `b **c", 80)), ["  a `b **c"]);
    }
    #[test]
    fn a_diff_has_the_right_numbers() {
        let d = "diff --git a/a.txt b/a.txt\nindex 1..2 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -3,3 +3,3 @@ fn x\n keep\n-old\n+new\n end\n\\ No newline at end of file\ndiff --git a/b b/b\nnew file mode 100644\n--- /dev/null\n+++ b/b\n@@ -0,0 +1 @@\n+--- hi\n";
        assert_eq!(text(&diff(d)), ["  a.txt  +1 −1", "     3   keep", "     4 - old", "     4 + new", "     5   end", "", "  b  +1", "     1 + --- hi"].map(String::from));
    }
    #[test]
    fn test_runners_are_understood() {
        assert_eq!(tally("Tests  1 failed | 41 passed (42)", false).as_deref(), Some("1 failed"));
        assert_eq!(tally("ℹ pass 12\nℹ fail 0", true).as_deref(), Some("12 passed"));
        assert_eq!(tally("# fail 2", false).as_deref(), Some("2 failed"));
        assert_eq!(tally("expected right", false), None);
    }
}
