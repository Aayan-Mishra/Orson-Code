//! The box for typing, and the lists that open above it.

use crate::line;
use crate::text::*;
use crate::tty::Key;
use serde_json::Value;

/// What's being typed. The caret is a place in bytes, always between two characters.
#[derive(Default)]
pub struct Input { text: String, caret: usize, pub past: Vec<String>, /** Which earlier message is shown, and what was typed before. */ back: Option<(usize, String)> }
impl Input {
    pub fn text(&self) -> &str { &self.text }
    pub fn is_empty(&self) -> bool { self.text.is_empty() }
    pub fn set(&mut self, t: &str) { self.text = t.into(); self.caret = t.len(); self.back = None; }
    pub fn clear(&mut self) { self.set(""); }
    /// Sent, so it's one of the earlier messages from here on.
    pub fn keep(&mut self, t: &str) { if self.past.last().is_none_or(|p| p != t) { self.past.push(t.into()); } self.clear(); }
    pub fn put(&mut self, t: &str) {
        let t: String = t.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect();
        self.text.insert_str(self.caret, &t); self.caret += t.len(); self.back = None;
    }
    pub fn ends_with_backslash(&self) -> bool { self.caret == self.text.len() && self.text.ends_with('\\') }
    fn before(&self) -> usize { self.text[..self.caret].chars().next_back().map_or(0, char::len_utf8) }
    fn after(&self) -> usize { self.text[self.caret..].chars().next().map_or(0, char::len_utf8) }
    fn word_start(&self) -> usize { let t = self.text[..self.caret].trim_end(); t.rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8)) }
    fn word_end(&self) -> usize { let rest = &self.text[self.caret..]; let gap = rest.len() - rest.trim_start().len(); self.caret + gap + rest[gap..].find(char::is_whitespace).unwrap_or(rest.len() - gap) }
    fn line_start(&self) -> usize { self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1) }
    fn line_end(&self) -> usize { self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i) }
    fn cut(&mut self, from: usize, to: usize) { self.text.replace_range(from..to, ""); self.caret = from; }
    pub fn back(&mut self) { self.cut(self.caret - self.before(), self.caret); }
    pub fn key(&mut self, k: Key) {
        match k {
            Key::Char(c) => self.put(c.encode_utf8(&mut [0; 4])),
            Key::Paste(t) => self.put(&t),
            Key::NewLine => self.put("\n"),
            Key::Back => self.back(),
            Key::Delete => { let n = self.after(); self.cut(self.caret, self.caret + n); }
            Key::WordBack => self.cut(self.word_start(), self.caret),
            Key::ToStart => self.cut(self.line_start(), self.caret),
            Key::ToEnd => self.cut(self.caret, self.line_end()),
            Key::Left => self.caret -= self.before(),
            Key::Right => self.caret += self.after(),
            Key::WordLeft => self.caret = self.word_start(),
            Key::WordRight => self.caret = self.word_end(),
            Key::Home => self.caret = self.line_start(),
            Key::End => self.caret = self.line_end(),
            Key::Up => if self.line_start() > 0 { self.over(self.line_start() - 1); } else { self.earlier(true); },
            Key::Down => if self.line_end() < self.text.len() { self.over(self.line_end() + 1); } else { self.earlier(false); },
            _ => {}
        }
    }
    /// To the same column of the line that `at` is in.
    fn over(&mut self, at: usize) {
        let col = self.text[self.line_start()..self.caret].chars().count();
        self.caret = at; self.caret = self.line_start();
        for _ in 0..col { if self.caret < self.line_end() { self.caret += self.after(); } }
    }
    fn earlier(&mut self, up: bool) {
        let (at, typed) = self.back.take().unwrap_or_else(|| (self.past.len(), self.text.clone()));
        let to = if up { at.saturating_sub(1) } else { at + 1 };
        // Past the last one is what was being typed.
        if to >= self.past.len() { self.set(&typed); return; }
        self.set(&self.past[to].clone());
        self.back = Some((to, typed));
    }

    /// The part of a file's name after an @ that's being typed.
    pub fn at_word(&self) -> Option<&str> {
        let b = &self.text[..self.caret];
        b[b.rfind(char::is_whitespace).map_or(0, |i| i + b[i..].chars().next().map_or(1, char::len_utf8))..].strip_prefix('@')
    }
    pub fn finish_word(&mut self, with: &str) {
        let Some(n) = self.at_word().map(str::len) else { return };
        self.cut(self.caret - n, self.caret);
        self.put(&format!("{with} "));
    }
    /// What the open list should look for.
    pub fn sought(&self) -> &str { self.at_word().or(self.text.strip_prefix('/')).unwrap_or("") }

    /// Its lines, no more than `rows`, and where the caret is in them.
    pub fn draw(&self, cols: usize, rows: usize, hint: &str) -> (Vec<Line>, (usize, usize)) {
        if self.text.is_empty() { return (vec![line![AMBER "› ", DIM hint]], (0, 2)); }
        let room = cols.saturating_sub(3).max(4);
        let (mut lines, mut used, mut at) = (vec![String::new()], 0, (0, 0));
        for (i, c) in self.text.char_indices().chain([(self.text.len(), ' ')]) {
            let w = wide(c);
            if c != '\n' && used + w > room { lines.push(String::new()); used = 0; }
            if i == self.caret { at = (lines.len() - 1, used); }
            if i == self.text.len() { break; }
            if c == '\n' { lines.push(String::new()); used = 0; } else { lines.last_mut().expect("there's always one").push(c); used += w; }
        }
        let from = (at.0 + 1).saturating_sub(rows).min(lines.len().saturating_sub(rows));
        let out = lines.into_iter().enumerate().skip(from).take(rows).map(|(i, l)| if i == 0 { line![AMBER "› ", l] } else { line!["  ", l] }).collect();
        (out, (at.0 - from, at.1 + 2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What { Command, File, Thread, Access, Agent, Sure }
#[derive(Clone)]
pub struct Item { pub key: String, show: Line, pub value: Value, find: String, alone: bool, under: Option<&'static str> }
impl Item {
    pub fn new(key: &str, show: Line, value: Value) -> Item { Item { key: key.into(), show, value, find: key.to_lowercase(), alone: false, under: None } }
    /// Can be found by this as well.
    pub fn also(mut self, find: &str) -> Item { self.find = format!("{} {}", self.find, find.to_lowercase()); self }
    /// Can't be on a team.
    pub fn alone(mut self) -> Item { self.alone = true; self }
    pub fn under(mut self, title: &'static str) -> Item { self.under = Some(title); self }
}

pub struct Menu { pub what: What, title: String, pub items: Vec<Item>, pub at: usize, pub find: String, pub picked: Vec<Value>, /** What the columns are, if there are any. */ pub heads: Line }
impl Menu {
    pub fn new(what: What, title: &str, items: Vec<Item>) -> Menu { Menu { what, title: title.into(), items, at: 0, find: String::new(), picked: vec![], heads: vec![] } }
    /// Whether it takes over the keys, instead of following what's typed below it.
    pub fn modal(&self) -> bool { !matches!(self.what, What::Command | What::File) }
    fn hits(&self, sought: &str) -> Vec<&Item> {
        let q = (if self.modal() { &self.find } else { sought }).to_lowercase();
        if q.is_empty() { return self.items.iter().collect(); }
        let mut l: Vec<(usize, &Item)> = self.items.iter().filter_map(|i| {
            // Names count for more than the folders they're in.
            let name = i.find.rsplit('/').next().unwrap_or(&i.find);
            let rank = if i.find.starts_with(&q) || (self.what == What::File && name.starts_with(&q)) { 0 } else if self.what == What::File && name.contains(&q) { 1 }
                else if q.split_whitespace().all(|w| i.find.contains(w)) && (self.what != What::Command) { 2 } else { return None };
            Some((if self.what == What::File { rank } else { 0 }, i))
        }).collect();
        l.sort_by_key(|x| x.0);
        l.into_iter().map(|x| x.1).collect()
    }
    pub fn any(&self, sought: &str) -> bool { !self.hits(sought).is_empty() }
    pub fn step(&mut self, by: isize, sought: &str) { let n = self.hits(sought).len(); if n > 0 { self.at = (self.at.min(n - 1) as isize + by).rem_euclid(n as isize) as usize; } }
    pub fn chosen(&self, sought: &str) -> Option<&Item> { let l = self.hits(sought); l.get(self.at.min(l.len().max(1) - 1)).copied() }
    /// Put it on the team, or take it off again.
    pub fn pick(&mut self) {
        let Some(v) = self.chosen("").filter(|i| !i.alone).map(|i| i.value.clone()) else { return };
        match self.picked.iter().position(|p| *p == v) { Some(i) => { self.picked.remove(i); } None => self.picked.push(v) }
    }
    /// The team, with the one under the cursor.
    pub fn team(&self) -> Vec<Value> {
        if self.picked.is_empty() { return vec![]; }
        let here = self.chosen("").filter(|i| !i.alone).map(|i| i.value.clone()).filter(|v| !self.picked.contains(v));
        self.picked.iter().cloned().chain(here).collect()
    }
    pub fn type_(&mut self, k: Key) {
        if !matches!(self.what, What::Agent | What::Thread) { return; }
        match k { Key::Char(c) => self.find.push(c), Key::Paste(t) => self.find += t.lines().next().unwrap_or_default(), Key::Back => { self.find.pop(); } Key::WordBack | Key::ToStart => self.find.clear(), _ => return }
        self.at = 0;
    }
    /// Its lines, and where the caret goes if it isn't in the box below.
    pub fn draw(&self, sought: &str, rows: usize, cols: usize) -> (Vec<Line>, Option<(usize, usize)>) {
        let (l, mut out, mut caret) = (self.hits(sought), vec![], None);
        if self.modal() {
            let mut t = line!["  ", BOLD &self.title];
            if matches!(self.what, What::Agent | What::Thread) {
                t.push(Span("  ".into(), PLAIN));
                caret = Some((0, width_of(&t) + width(&self.find)));
                t.push(if self.find.is_empty() { Span("type to search".into(), DIM) } else { Span(self.find.clone(), PLAIN) });
            }
            out.extend([t, cut(&self.heads, cols)]);
        }
        let at = self.at.min(l.len().max(1) - 1);
        let from = (at + 1).saturating_sub(rows - rows.min(2) / 2).min(l.len().saturating_sub(rows));
        let mut under = None;
        for (i, it) in l.iter().enumerate().skip(from).take(rows) {
            if it.under != under { if i > from { out.push(vec![]); } if let Some(u) = it.under { out.push(line!["  ", DIM u]); } under = it.under; }
            let place = self.picked.iter().position(|p| *p == it.value);
            let mut row = if i == at { line!["  ", AMBER "› "] } else if place.is_some() { line!["  ", GREEN "✓ "] } else { line!["    "] };
            row.extend(it.show.iter().enumerate().map(|(n, Span(t, s))| Span(t.clone(), if i == at && n == 0 && *s == PLAIN { BOLD } else { *s })));
            if let Some(n) = place { if row.last().is_some_and(|s| s.1 == DIM) { row.pop(); } row.push(Span(if n == 0 { "  leads".into() } else { "  on the team".into() }, GREEN)); }
            out.push(cut(&row, cols));
        }
        if l.is_empty() { out.push(line!["    ", DIM if self.items.is_empty() { "Looking for your agents" } else { "Nothing by that name" }]); }
        if l.len() > rows { out.push(line!["    ", DIM format!("{} of {}", at + 1, l.len())]); }
        out.push(vec![]);
        if self.modal() { out.extend([line!["  ", DIM if self.what == What::Agent { "↑↓ to choose, enter to use, tab to add it to a team, esc to go back" } else { "↑↓ to choose, enter to use, esc to go back" }], vec![]]); }
        (out, caret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line;
    use serde_json::json;
    fn typed(t: &str) -> Input { let mut i = Input::default(); i.put(t); i }

    #[test]
    fn editing_keeps_whole_characters() {
        let mut i = typed("né ja\nzwei");
        for k in [Key::Up, Key::WordLeft, Key::Left, Key::Back] { i.key(k); }
        assert_eq!(i.text(), "n ja\nzwei");
        for k in [Key::End, Key::WordBack, Key::ToStart, Key::Delete] { i.key(k); }
        assert_eq!(i.text(), "zwei");
        i.key(Key::Paste("a\x1b[2J\tb".into()));
        assert_eq!(i.text(), "a[2J\tbzwei");
    }
    #[test]
    fn earlier_messages_come_back_and_so_does_what_was_typed() {
        let mut i = Input::default();
        i.keep("one"); i.keep("two"); i.put("new");
        let mut see = |k: Key| { i.key(k); i.text().to_string() };
        assert_eq!([see(Key::Up), see(Key::Up), see(Key::Up), see(Key::Down), see(Key::Down), see(Key::Down)], ["two", "one", "one", "two", "new", "new"]);
    }
    #[test]
    fn the_caret_is_where_the_text_is() {
        let i = typed("abcdefghij");
        assert_eq!(i.draw(10, 5, ""), (vec![line![AMBER "› ", "abcdefg"], line!["  ", "hij"]], (1, 5)));
        // A caret after a full line goes to the next one.
        assert_eq!(typed("abcdefg").draw(10, 5, "").1, (1, 2));
        assert_eq!(typed("a\nb\nc").draw(10, 2, "").0.len(), 2);
        assert_eq!(typed("a\nb\nc").draw(10, 2, "").1, (1, 3));
    }
    #[test]
    fn files_are_finished_in_place() {
        let mut i = typed("look at @src/a now");
        for _ in 0..4 { i.key(Key::Left); }
        assert_eq!(i.at_word(), Some("src/a"));
        i.finish_word("src/app.rs");
        assert_eq!(i.text(), "look at @src/app.rs  now");
        assert_eq!(typed("me@home").at_word(), None);
    }
    #[test]
    fn lists_find_names_first() {
        let m = Menu::new(What::File, "", ["src/chat/x.rs", "lib/chat.rs", "b.rs"].map(|f| Item::new(f, line![f], Value::Null)).into());
        assert_eq!(m.chosen("chat").unwrap().key, "lib/chat.rs");
        assert!(!m.any("zzz"));
    }
    #[test]
    fn a_team_has_the_one_under_the_cursor_too() {
        let mut m = Menu::new(What::Agent, "", vec![Item::new("auto", line!["Auto"], json!(0)).alone(), Item::new("a", line!["A"], json!(1)), Item::new("b", line!["B"], json!(2))]);
        m.pick(); assert!(m.picked.is_empty());
        m.step(1, ""); m.pick(); assert_eq!(m.team(), [json!(1)]);
        m.step(1, ""); assert_eq!(m.team(), [json!(1), json!(2)]);
        m.step(1, ""); assert_eq!(m.team(), [json!(1)], "Auto isn't someone");
    }
}
