//! JSONC (JSON + `//` and `/* */` comments + trailing commas) parser that
//! keeps a `line:col` on EVERY value and key, so semantic theme errors can
//! name the exact place in the author's file (docs/THEMING-DESIGN.md § 4:
//! one pass yields both the value tree and the position index).
//!
//! Positions are 1-based; `col` counts characters (not bytes). `\r\n` is one
//! newline (Windows editors), a leading BOM is stripped by [`parse`].
//! Nesting deeper than 32, duplicate keys, and objects with more than
//! [`MAX_OBJECT_MEMBERS`] members are syntax errors, so the tree is bounded
//! and unambiguous before any theme logic sees it.

use std::collections::HashSet;

/// v1017 (card t_6c7d0332): member cap per JSONC object. A real theme stays
/// far below this (a whole theme is <200 keys); the cap turns a key-heavy
/// hostile file into a fast, stated diagnostic instead of an unbounded parse
/// the `MAX_BYTES` file cap cannot bound. Mirrors `theme::MAX_VARS`.
pub const MAX_OBJECT_MEMBERS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub enum Val {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Node>),
    Obj(Vec<Member>),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub pos: Pos,
    pub val: Val,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub key: String,
    pub key_pos: Pos,
    pub node: Node,
}

#[derive(Clone, Debug)]
pub struct ParseError {
    pub pos: Pos,
    pub msg: String,
}

impl Node {
    /// Object member lookup by key.
    pub fn get(&self, key: &str) -> Option<&Node> {
        match &self.val {
            Val::Obj(m) => m.iter().find(|m| m.key == key).map(|m| &m.node),
            _ => None,
        }
    }
    /// The JSON type name used in error messages.
    pub fn kind(&self) -> &'static str {
        match self.val {
            Val::Null => "null",
            Val::Bool(_) => "a boolean",
            Val::Num(_) => "a number",
            Val::Str(_) => "a string",
            Val::Arr(_) => "an array",
            Val::Obj(_) => "an object",
        }
    }
}

struct P {
    c: Vec<char>,
    i: usize,
    line: u32,
    col: u32,
}

type R<T> = Result<T, ParseError>;

/// Parse a theme document. Strips a leading BOM; accepts CRLF.
pub fn parse(src: &str) -> R<Node> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut p = P { c: src.chars().collect(), i: 0, line: 1, col: 1 };
    p.ws()?;
    let v = p.value(0)?;
    p.ws()?;
    if p.i < p.c.len() {
        return Err(p.err("unexpected characters after the top-level value"));
    }
    Ok(v)
}

impl P {
    fn pos(&self) -> Pos {
        Pos { line: self.line, col: self.col }
    }
    fn err(&self, msg: &str) -> ParseError {
        ParseError { pos: self.pos(), msg: msg.to_string() }
    }
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let ch = self.c.get(self.i).copied()?;
        self.i += 1;
        match ch {
            '\n' => {
                self.line += 1;
                self.col = 1;
            }
            '\r' => {} // CR never advances the column; the LF resets it
            _ => self.col += 1,
        }
        Some(ch)
    }
    /// Whitespace + comments.
    fn ws(&mut self) -> R<()> {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('/') => match self.c.get(self.i + 1) {
                    Some('/') => {
                        while let Some(c) = self.peek() {
                            if c == '\n' {
                                break;
                            }
                            self.bump();
                        }
                    }
                    Some('*') => {
                        let at = self.pos();
                        self.bump();
                        self.bump();
                        loop {
                            match self.peek() {
                                None => {
                                    return Err(ParseError {
                                        pos: at,
                                        msg: "unterminated /* comment".into(),
                                    })
                                }
                                Some('*') if self.c.get(self.i + 1) == Some(&'/') => {
                                    self.bump();
                                    self.bump();
                                    break;
                                }
                                _ => {
                                    self.bump();
                                }
                            }
                        }
                    }
                    _ => return Err(self.err("unexpected '/'")),
                },
                _ => return Ok(()),
            }
        }
    }
    fn value(&mut self, depth: u32) -> R<Node> {
        if depth > 32 {
            return Err(self.err("nesting deeper than 32 levels"));
        }
        let pos = self.pos();
        let val = match self.peek() {
            None => return Err(self.err("expected a value, found end of file")),
            Some('{') => self.object(depth)?,
            Some('[') => self.array(depth)?,
            Some('"') => Val::Str(self.string()?),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number()?,
            Some(c) if c.is_ascii_alphabetic() => self.literal()?,
            Some(_) => return Err(self.err("expected a value")),
        };
        Ok(Node { pos, val })
    }
    fn literal(&mut self) -> R<Val> {
        let at = self.pos();
        let mut w = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphabetic() {
                w.push(c);
                self.bump();
            } else {
                break;
            }
        }
        match w.as_str() {
            "true" => Ok(Val::Bool(true)),
            "false" => Ok(Val::Bool(false)),
            "null" => Ok(Val::Null),
            _ => Err(ParseError { pos: at, msg: format!("expected a value, found `{w}`") }),
        }
    }
    fn number(&mut self) -> R<Val> {
        let at = self.pos();
        let mut w = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E') {
                w.push(c);
                self.bump();
            } else {
                break;
            }
        }
        match w.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(Val::Num(n)),
            _ => Err(ParseError { pos: at, msg: format!("invalid number `{w}`") }),
        }
    }
    fn string(&mut self) -> R<String> {
        let at = self.pos();
        self.bump(); // opening quote
        let mut s = String::new();
        loop {
            let Some(c) = self.bump() else {
                return Err(ParseError { pos: at, msg: "unterminated string".into() });
            };
            match c {
                '"' => return Ok(s),
                '\\' => {
                    let Some(e) = self.bump() else {
                        return Err(ParseError { pos: at, msg: "unterminated string".into() });
                    };
                    match e {
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        '/' => s.push('/'),
                        'b' => s.push('\u{8}'),
                        'f' => s.push('\u{c}'),
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        'u' => {
                            let mut hex = String::new();
                            for _ in 0..4 {
                                match self.peek() {
                                    Some(h) if h.is_ascii_hexdigit() => {
                                        hex.push(h);
                                        self.bump();
                                    }
                                    _ => return Err(self.err("bad \\u escape")),
                                }
                            }
                            let cp = u32::from_str_radix(&hex, 16).unwrap_or(0xfffd);
                            s.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                        }
                        _ => return Err(self.err("unknown string escape")),
                    }
                }
                c if (c as u32) < 0x20 && c != '\t' => {
                    return Err(self.err("raw control character in string (use an escape)"))
                }
                c => s.push(c),
            }
        }
    }
    fn array(&mut self, depth: u32) -> R<Val> {
        self.bump(); // [
        let mut items = Vec::new();
        loop {
            self.ws()?;
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(Val::Arr(items));
                }
                None => return Err(self.err("unterminated array")),
                _ => {}
            }
            items.push(self.value(depth + 1)?);
            self.ws()?;
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {}
                _ => return Err(self.err("expected ',' or ']' in array")),
            }
        }
    }
    fn object(&mut self, depth: u32) -> R<Val> {
        self.bump(); // {
        let mut members: Vec<Member> = Vec::new();
        // v1017 (card t_6c7d0332): O(n) duplicate-key detection. The old
        // `members.iter().any(..)` scan made a key-heavy object O(n^2) —
        // 262 KiB of ~29k keys stalled the GUI thread ~0.8 s per file (boot,
        // reload, hot-re-scan) — so MAX_BYTES could not bound parse time.
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            self.ws()?;
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(Val::Obj(members));
                }
                Some('"') => {}
                None => return Err(self.err("unterminated object")),
                _ => return Err(self.err("expected a \"key\" or '}'")),
            }
            let key_pos = self.pos();
            let key = self.string()?;
            // v1017: stated member cap — bounds parse time by member count
            // as well as by the loader's MAX_BYTES.
            if members.len() >= MAX_OBJECT_MEMBERS {
                return Err(ParseError {
                    pos: key_pos,
                    msg: format!("too many object members (max {MAX_OBJECT_MEMBERS})"),
                });
            }
            if !seen.insert(key.clone()) {
                return Err(ParseError { pos: key_pos, msg: format!("duplicate key \"{key}\"") });
            }
            self.ws()?;
            if self.peek() != Some(':') {
                return Err(self.err("expected ':' after key"));
            }
            self.bump();
            self.ws()?;
            let node = self.value(depth + 1)?;
            members.push(Member { key, key_pos, node });
            self.ws()?;
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {}
                _ => return Err(self.err("expected ',' or '}' in object")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v302_theme_jsonc_comments_commas_positions() {
        let src = "// head\n{\n  /* c */ \"a\": 1, // t\n  \"b\": [1, 2,],\n  \"c\": \"x//y\",\n}\n";
        let n = parse(src).unwrap();
        let Val::Obj(m) = &n.val else { panic!() };
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].key_pos, Pos { line: 3, col: 11 });
        assert_eq!(m[0].node.pos, Pos { line: 3, col: 16 });
        assert_eq!(n.get("c").and_then(|c| match &c.val { Val::Str(s) => Some(s.clone()), _ => None }).unwrap(), "x//y");
    }

    #[test]
    fn v302_theme_jsonc_crlf_bom_columns() {
        let src = "\u{feff}{\r\n  \"a\": tru\r\n}";
        let e = parse(src).unwrap_err();
        assert_eq!(e.pos.line, 2, "{e:?}");
        assert!(e.msg.contains("tru"), "{e:?}");
        let ok = parse("\u{feff}{\r\n\"k\": 1\r\n}").unwrap();
        assert_eq!(ok.get("k").unwrap().pos, Pos { line: 2, col: 6 });
    }

    #[test]
    fn v302_theme_jsonc_rejects_garbage() {
        for bad in ["", "{", "[1,", "{\"a\" 1}", "{\"a\":1 \"b\":2}", "\"abc", "/* open", "{\"a\":1,\"a\":2}", "1 2", "{\"a\":\"\\q\"}"] {
            assert!(parse(bad).is_err(), "must reject {bad:?}");
        }
        // nesting bound
        let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
        assert!(parse(&deep).unwrap_err().msg.contains("nesting"));
    }

    /// One JSONC object with `keys` unique members, one per line.
    fn member_object(keys: usize) -> String {
        let mut s = String::from("{\n");
        for i in 0..keys {
            s.push_str(&format!("\"k{i}\":{i},\n"));
        }
        s.push_str("}\n");
        s
    }

    // v1017 (card t_6c7d0332): the duplicate-key check used to scan every
    // member for every member (O(n^2) per object), so the 256 KiB file cap
    // did not bound parse time — a 262 KiB object of ~29k keys stalled the
    // GUI thread ~0.8 s per file, on boot/reload/hot-re-scan. Fix: per-object
    // hash set (O(n) dedup) + a stated member cap. 512 = MAX_OBJECT_MEMBERS.

    #[test]
    fn v1017_jsonc_twenty_k_object_rejected_at_member_cap() {
        // The card's 20k-key shape: refused with the cap STATED in the
        // message, not parsed (pre-fix it parses Ok after ~0.8 s in release).
        let src = member_object(20_000);
        let err = parse(&src).unwrap_err();
        assert!(err.msg.contains("512"), "cap must be stated: {err:?}");
    }

    #[test]
    fn v1017_jsonc_member_cap_boundary() {
        // Exactly at the cap: parses.
        let n = parse(&member_object(512)).unwrap();
        let Val::Obj(m) = &n.val else { panic!() };
        assert_eq!(m.len(), 512);
        // One over: rejected, cap stated in the message.
        let err = parse(&member_object(513)).unwrap_err();
        assert!(err.msg.contains("512"), "cap must be stated: {err:?}");
    }

    #[test]
    fn v1017_jsonc_dup_key_rejected_below_cap() {
        // The cap must not mask duplicate keys below it: 500 unique + a
        // repeat of k0 at line 502 → duplicate-key error AT that position.
        let mut src = String::from("{\n");
        for i in 0..500 {
            src.push_str(&format!("\"k{i}\":{i},\n"));
        }
        src.push_str("\"k0\":0,\n}\n");
        let err = parse(&src).unwrap_err();
        assert!(err.msg.contains("duplicate key"), "{err:?}");
        assert_eq!(err.pos.line, 502, "{err:?}");
    }
}
