//! A small JSON reader that remembers where everything stood, so that a file can
//! be changed in one place and keep the rest byte for byte: unknown fields,
//! number spelling, layout. Comments (`//` and `/* */`) are allowed and kept.

use core::fmt;
use core::ops::Range;

/// A value and its place in the text.
#[derive(Clone, PartialEq, Debug)]
pub struct Node {
    /// Bytes of the value in the text.
    pub span: Range<usize>,
    /// The value.
    pub value: Value,
}

/// A JSON value.
#[derive(Clone, PartialEq, Debug)]
#[allow(missing_docs)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Node>),
    /// In file order. A name may appear twice; see [`Node::get`].
    Object(Vec<(String, Node)>),
}

/// What is wrong, and at which byte.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct JsonError {
    /// The problem.
    pub what: &'static str,
    /// Byte offset in the text.
    pub at: usize,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.what, self.at)
    }
}

impl std::error::Error for JsonError {}

impl Node {
    /// The entries, if this is an object.
    pub fn entries(&self) -> Option<&[(String, Node)]> {
        if let Value::Object(e) = &self.value { Some(e) } else { None }
    }
    /// The elements, if this is an array.
    pub fn elements(&self) -> Option<&[Node]> {
        if let Value::Array(e) = &self.value { Some(e) } else { None }
    }
    /// The text, if this is a string.
    pub fn text(&self) -> Option<&str> {
        if let Value::String(s) = &self.value { Some(s) } else { None }
    }
    /// The number. True and false count as 1 and 0, as in Apple's NSNumber.
    pub fn number(&self) -> Option<f64> {
        match self.value {
            Value::Number(n) => Some(n),
            Value::Bool(b) => Some(f64::from(u8::from(b))),
            _ => None,
        }
    }
    /// The entry called `name`. A name that is there twice is an error: readers
    /// disagree on which one counts.
    pub fn get(&self, name: &str) -> Result<Option<&Node>, JsonError> {
        let mut found = self.entries().unwrap_or_default().iter().filter(|(n, _)| n == name);
        let first = found.next();
        match found.next() {
            Some((_, twice)) => Err(JsonError { what: "a name appears twice", at: twice.span.start }),
            None => Ok(first.map(|(_, n)| n)),
        }
    }
}

const MAX_DEPTH: u32 = 64;

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

/// Reads one JSON document.
pub fn parse(text: &str) -> Result<Node, JsonError> {
    let mut r = Reader { text, at: 0 };
    if text.starts_with('\u{FEFF}') {
        r.at = 3;
    }
    let root = r.value(0)?;
    r.space()?;
    if r.at < text.len() { r.fail("text after the end") } else { Ok(root) }
}

impl Reader<'_> {
    fn fail<T>(&self, what: &'static str) -> Result<T, JsonError> {
        Err(JsonError { what, at: self.at })
    }
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }
    fn space(&mut self) -> Result<(), JsonError> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => self.at += 1,
                Some(b'/') if self.rest().starts_with("//") => {
                    self.at += self.rest().find('\n').unwrap_or(self.rest().len());
                }
                Some(b'/') if self.rest().starts_with("/*") => match self.rest()[2..].find("*/") {
                    Some(n) => self.at += n + 4,
                    None => return self.fail("a comment without an end"),
                },
                _ => return Ok(()),
            }
        }
    }
    fn take(&mut self, byte: u8) -> bool {
        let hit = self.peek() == Some(byte);
        self.at += usize::from(hit);
        hit
    }

    fn value(&mut self, depth: u32) -> Result<Node, JsonError> {
        if depth > MAX_DEPTH {
            return self.fail("nested too deeply");
        }
        self.space()?;
        let start = self.at;
        let value = match self.peek() {
            Some(b'{') => self.object(depth)?,
            Some(b'[') => self.array(depth)?,
            Some(b'"') => Value::String(self.string()?),
            Some(b'-' | b'0'..=b'9') => self.number()?,
            _ => {
                let words = [("null", Value::Null), ("true", Value::Bool(true)), ("false", Value::Bool(false))];
                match words.into_iter().find(|(w, _)| self.rest().starts_with(w)) {
                    Some((w, v)) => {
                        self.at += w.len();
                        v
                    }
                    None => return self.fail("not a value"),
                }
            }
        };
        Ok(Node { span: start..self.at, value })
    }

    fn object(&mut self, depth: u32) -> Result<Value, JsonError> {
        self.at += 1;
        let mut entries = Vec::new();
        self.space()?;
        if self.take(b'}') {
            return Ok(Value::Object(entries));
        }
        loop {
            self.space()?;
            if self.peek() != Some(b'"') {
                return self.fail("a name was expected");
            }
            let name = self.string()?;
            self.space()?;
            if !self.take(b':') {
                return self.fail("':' was expected");
            }
            entries.push((name, self.value(depth + 1)?));
            self.space()?;
            if self.take(b'}') {
                return Ok(Value::Object(entries));
            }
            if !self.take(b',') {
                return self.fail("',' or '}' was expected");
            }
        }
    }

    fn array(&mut self, depth: u32) -> Result<Value, JsonError> {
        self.at += 1;
        let mut elements = Vec::new();
        self.space()?;
        if self.take(b']') {
            return Ok(Value::Array(elements));
        }
        loop {
            elements.push(self.value(depth + 1)?);
            self.space()?;
            if self.take(b']') {
                return Ok(Value::Array(elements));
            }
            if !self.take(b',') {
                return self.fail("',' or ']' was expected");
            }
        }
    }

    fn digits(&mut self) -> usize {
        let from = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - from
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.at;
        self.take(b'-');
        let zero = self.peek() == Some(b'0');
        let whole = self.digits();
        if whole == 0 || (zero && whole > 1) {
            return self.fail("not a number");
        }
        if self.take(b'.') && self.digits() == 0 {
            return self.fail("not a number");
        }
        if self.take(b'e') || self.take(b'E') {
            let _ = self.take(b'+') || self.take(b'-');
            if self.digits() == 0 {
                return self.fail("not a number");
            }
        }
        match self.text[start..self.at].parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(Value::Number(n)),
            _ => self.fail("a number out of range"),
        }
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let code = self.rest().get(..4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match code.and_then(|h| u32::from_str_radix(h, 16).ok()) {
            Some(n) => {
                self.at += 4;
                Ok(n)
            }
            None => self.fail("a bad \\u escape"),
        }
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let plain = self.rest().find(|c: char| c == '"' || c == '\\' || c < ' ');
            let Some(n) = plain else { return self.fail("a text without an end") };
            out.push_str(&self.rest()[..n]);
            self.at += n;
            if self.take(b'"') {
                return Ok(out);
            }
            if !self.take(b'\\') {
                return self.fail("a control character in a text");
            }
            let escape = self.peek();
            self.at += 1;
            out.push(match escape {
                Some(c @ (b'"' | b'\\' | b'/')) => char::from(c),
                Some(b'b') => '\u{8}',
                Some(b'f') => '\u{C}',
                Some(b'n') => '\n',
                Some(b'r') => '\r',
                Some(b't') => '\t',
                Some(b'u') => {
                    let mut code = self.hex4()?;
                    if (0xD800..0xDC00).contains(&code) && self.rest().starts_with("\\u") {
                        self.at += 2;
                        let low = self.hex4()?;
                        if !(0xDC00..0xE000).contains(&low) {
                            return self.fail("half a surrogate pair");
                        }
                        code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                    }
                    match char::from_u32(code) {
                        Some(c) => c,
                        None => return self.fail("half a surrogate pair"),
                    }
                }
                _ => {
                    self.at -= 1;
                    return self.fail("an unknown escape");
                }
            });
        }
    }
}

/// A text as a JSON string.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Replaces pieces of a text. Everything else stays byte for byte.
#[derive(Default)]
pub struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    /// Puts `new` in place of `span`. An empty span inserts. Spans must not
    /// overlap.
    pub fn replace(&mut self, span: Range<usize>, new: impl Into<String>) {
        self.0.push((span, new.into()));
    }
    /// Sets an entry of an object, or adds it as the first one.
    pub fn set(&mut self, object: &Node, name: &str, new: &str) -> Result<(), JsonError> {
        if let Some(old) = object.get(name)? {
            self.replace(old.span.clone(), new);
        } else if let Some(entries) = object.entries() {
            let end = if entries.is_empty() { "" } else { "," };
            let after_brace = object.span.start + 1;
            self.replace(after_brace..after_brace, format!("\n  {} : {new}{end}", quote(name)));
        }
        Ok(())
    }
    /// The new text.
    pub fn apply(mut self, text: &str) -> String {
        self.0.sort_by_key(|(span, _)| span.start);
        let mut out = String::with_capacity(text.len() + 32);
        let mut from = 0;
        for (span, new) in &self.0 {
            out.push_str(&text[from..span.start]);
            out.push_str(new);
            from = span.end;
        }
        out.push_str(&text[from..]);
        out
    }
}
