//! json-splat: stream the top-level items of JSON arrays and objects.
//!
//! The input is never parsed into a tree. A byte scanner checks the JSON
//! grammar, finds where each item starts and ends, and copies the item's
//! bytes to the output with insignificant whitespace removed. Numbers,
//! string escapes and duplicate keys therefore come through exactly as
//! written, and memory use is about one item plus the read buffer.
//!
//! JSON Pointers (RFC 6901) or simple jq paths select what is splatted. As in jm,
//! a `-` token in a JSON Pointer matches every element of an array; in an object
//! it is an ordinary key. In a jq path, `[]` matches every element of an array.

use std::fmt;
use std::io::{self, Read, Write};

/// How the members of an object are written and, for the last two, the elements of an array
/// and scalars as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ObjectMode {
    /// One singleton object per member: `{"key":value}`.
    Singleton,
    /// Two lines per member: the key, then the value.
    KeyValue,
    /// One line per member: the key alone. Values are checked but not stored, and arrays,
    /// having no keys, produce nothing.
    Keys,
    /// One line per member, element or scalar: its path, a tab, and the value. The path is a
    /// jq path such as `.a[0]."b c"`, which [`Pointer::parse`] accepts.
    Paths,
    /// The same as `Paths`, but the path is a JSON array such as `["a",0,"b c"]`.
    ArrayPaths,
    /// One line per member or element: `{"key":"k","value":value}`, as given by jq's
    /// `to_entries[]`. The key of an element is its index.
    Entries,
    /// One CSV row for each element of an array, which must itself be an array.
    /// Strings are decoded and always quoted, `null` is an empty field, and a nested array or
    /// object is a quoted field that contains its JSON text. An object is an error.
    Csv,
    /// The same, but the row consists of tab-separated values. In strings, once decoded, and in
    /// the JSON text of nested values, a tab, line feed, carriage return or backslash is written
    /// as `\t`, `\n`, `\r` or `\\`. `null` is `\N`.
    Tsv,
}

/// Add `text` to `out` as a quoted CSV field.
fn quote(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    for &b in text {
        if b == b'"' {
            out.push(b'"');
        }
        out.push(b);
    }
    out.push(b'"');
}

/// Add `text` to `out` as a TSV field.
fn escape(out: &mut Vec<u8>, text: &[u8]) {
    for &b in text {
        match b {
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\\' => out.extend_from_slice(b"\\\\"),
            _ => out.push(b),
        }
    }
}

impl ObjectMode {
    fn with_paths(self) -> bool {
        matches!(self, ObjectMode::Paths | ObjectMode::ArrayPaths)
    }
}

/// What to write. An [`ObjectMode`] can be given wherever `Options` are expected; it means
/// that mode and no scalars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// How the members of an object, or all items, are written.
    pub mode: ObjectMode,
    /// Whether splatting a scalar writes the scalar itself, rather than nothing.
    pub scalars: bool,
}

impl From<ObjectMode> for Options {
    fn from(mode: ObjectMode) -> Self {
        Options { mode, scalars: false }
    }
}

/// What [`splat_report`] did.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Report {
    /// How many JSON values there were at the top level of the input.
    pub values: u64,
    /// How many elements, members and scalars were written.
    pub items: u64,
    /// For each pointer, in the order given, what it selected.
    pub selected: Vec<Selected>,
    /// With [`ObjectMode::Csv`] or [`ObjectMode::Tsv`], how many values the first row has.
    pub first_length: u64,
    /// In the same modes, how many rows differ in length from the first.
    pub ragged: u64,
    /// The number of the first such row, counting from 1, or 0 if there is none.
    pub first_ragged: u64,
}

/// What a pointer selected.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Selected {
    pub arrays: u64,
    pub objects: u64,
    pub scalars: u64,
    /// How many of the arrays and objects were empty.
    pub empty: u64,
    /// The largest number of tokens that led to a value, and the types of those values.
    depth: usize,
    types: [bool; 3],
}

const TYPES: [&str; 3] = ["an array", "an object", "a scalar"];

impl Selected {
    /// `depth` tokens of the pointer have led to a value that begins with `first`.
    fn reach(&mut self, depth: usize, first: Option<u8>) {
        if depth > self.depth {
            self.depth = depth;
            self.types = [false; 3];
        }
        if depth == self.depth {
            self.types[match first {
                Some(b'[') => 0,
                Some(b'{') => 1,
                _ => 2,
            }] = true;
        }
    }

    /// If `pointer`, for which this is the result, selected nothing, say how far it led.
    pub fn why_nothing(&self, pointer: &Pointer) -> Option<String> {
        let found: Vec<&str> = TYPES.iter().zip(self.types).filter(|(_, seen)| *seen).map(|(t, _)| *t).collect();
        (self.arrays + self.objects + self.scalars == 0 && !found.is_empty()).then(|| {
            format!(
                "found {} at {}, but nothing at {}",
                found.join(" and "),
                pointer.place(self.depth),
                pointer.place(self.depth + 1)
            )
        })
    }
}

/// An error, with the byte offset in the input at which it was detected.
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Syntax { offset: u64, msg: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Syntax { offset, msg } => write!(f, "{msg} at byte {offset}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

// ---------------------------------------------------------------------------
// Pointers: JSON Pointers and jq paths

/// Which elements of an array a token selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Elements {
    None,
    One(usize),
    All,
}

/// One step of a pointer: the object key it selects, if any, and the array elements.
/// In a JSON Pointer, `0` and `-` select both: which one applies depends on the document.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    key: Option<Vec<u8>>,
    elements: Elements,
}

impl Token {
    fn key(key: Vec<u8>) -> Token {
        Token { key: Some(key), elements: Elements::None }
    }
    fn matches_index(&self, i: usize) -> bool {
        self.elements == Elements::All || self.elements == Elements::One(i)
    }
    /// Could the two tokens select the same place in some document?
    fn compatible(&self, other: &Token) -> bool {
        let same_element = match (self.elements, other.elements) {
            (Elements::None, _) | (_, Elements::None) => false,
            (Elements::One(i), Elements::One(j)) => i == j,
            _ => true,
        };
        same_element || (self.key.is_some() && self.key == other.key)
    }
}

/// The element that `text` denotes, if it is "0" or digits without a leading 0.
/// No array has an element whose index is too large for a `usize`.
fn element(text: &[u8]) -> Elements {
    match text {
        b"0" | [b'1'..=b'9', ..] => {
            let n = std::str::from_utf8(text).ok().and_then(|s| s.parse().ok());
            n.map_or(Elements::None, Elements::One)
        }
        _ => Elements::None,
    }
}

/// Where in a document to splat, as given by a JSON Pointer (RFC 6901) or a jq path.
///
/// * JSON Pointers: `/features`, `/a~1b/0`, `/a/-/b`; `""` is the whole document.
/// * jq paths: `.features`, `."a/b"[0]`, `.a[].b`; `.` is the whole document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    text: String,
    tokens: Vec<Token>,
    /// Where in `text` each token ends.
    ends: Vec<usize>,
}

impl Pointer {
    /// The pointer to the whole document.
    pub fn root() -> Pointer {
        Pointer { text: String::new(), tokens: Vec::new(), ends: Vec::new() }
    }

    /// Parse a JSON Pointer or a jq path. A JSON Pointer is empty or starts with `/`, and a
    /// jq path starts with `.`, so it is always clear which one is meant.
    pub fn parse(text: &str) -> std::result::Result<Pointer, String> {
        let (tokens, ends) = match text.as_bytes().first() {
            None => (Vec::new(), Vec::new()),
            Some(b'/') => json_pointer(text)?,
            Some(b'.') => jq_path(text).map_err(|e| {
                format!("{text:?} is not a supported jq path: {e}\n(a path consists of .name, .\"any key\", [N] and [])")
            })?,
            _ => {
                return Err(format!(
                    "{text:?} is not a JSON Pointer or a jq path: it must be empty or start with '/' or '.'"
                ))
            }
        };
        Ok(Pointer { text: text.to_string(), tokens, ends })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Where the first `n` tokens lead, for a message.
    fn place(&self, n: usize) -> String {
        match n {
            0 => "the top level".into(),
            n => self.text[..self.ends[n - 1]].into(),
        }
    }

    /// Could some value selected by `self` contain, or be, a value selected by `other`?
    fn covers(&self, other: &Pointer) -> bool {
        self.tokens.len() <= other.tokens.len()
            && self.tokens.iter().zip(&other.tokens).all(|(a, b)| a.compatible(b))
    }
}

/// The tokens of a pointer, and where in its text each of them ends.
type Tokens = (Vec<Token>, Vec<usize>);

/// The tokens of a JSON Pointer that starts with `/`; every `~` must be `~0` or `~1`.
fn json_pointer(text: &str) -> std::result::Result<Tokens, String> {
    let (mut tokens, mut ends, mut end) = (Vec::new(), Vec::new(), 0);
    for raw in text[1..].split('/') {
        let mut key = Vec::with_capacity(raw.len());
        let mut it = raw.bytes();
        while let Some(b) = it.next() {
            if b == b'~' {
                match it.next() {
                    Some(b'0') => key.push(b'~'),
                    Some(b'1') => key.push(b'/'),
                    _ => return Err(format!("{text:?} is not a JSON Pointer: '~' must be followed by 0 or 1")),
                }
            } else {
                key.push(b);
            }
        }
        let elements = if key == b"-" { Elements::All } else { element(&key) };
        tokens.push(Token { key: Some(key), elements });
        end += 1 + raw.len();
        ends.push(end);
    }
    Ok((tokens, ends))
}

/// The tokens of a jq path that starts with `.`, such as `.a."b c"[0].d[]`. As in jq, a `.`
/// before `[` is optional, except at the beginning, and `["a"]` means the same as `."a"`.
fn jq_path(text: &str) -> Result<Tokens> {
    let mut s = Scanner::new(text.as_bytes());
    let (mut tokens, mut ends) = (Vec::new(), Vec::new());
    s.expect(b'.')?;
    if s.peek()?.is_none() {
        return Ok((tokens, ends));
    }
    let mut after_dot = true;
    loop {
        let mut item = Out::new(true);
        let next = s.peek()?;
        match next {
            Some(b'[') => {
                s.pos += 1;
                tokens.push(match s.peek()? {
                    Some(b']') => Token { key: None, elements: Elements::All },
                    Some(b'"') => {
                        s.pos += 1;
                        s.string(&mut item)?;
                        Token::key(decode_string(&item.buf))
                    }
                    Some(b'0'..=b'9') => {
                        s.digits(&mut item)?;
                        if item.buf[0] == b'0' && item.buf.len() > 1 {
                            return s.err("an index must not have a leading 0");
                        }
                        Token { key: None, elements: element(&item.buf) }
                    }
                    _ => return s.err("expected ']', a string or an index such as 0"),
                });
                s.expect(b']')?;
            }
            Some(b'"') if after_dot => {
                s.pos += 1;
                s.string(&mut item)?;
                tokens.push(Token::key(decode_string(&item.buf)));
            }
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') if after_dot => {
                while let Some(c @ (b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'0'..=b'9')) = s.peek()? {
                    item.push(c);
                    s.pos += 1;
                }
                tokens.push(Token::key(item.buf));
            }
            Some(b'.') if !after_dot => {
                s.pos += 1;
                after_dot = true;
                continue;
            }
            None if !after_dot => return Ok((tokens, ends)),
            _ => {
                let want = if after_dot { "a name, a string or '['" } else { "'.', '[' or the end" };
                return s.err(format!("expected {want}, found {}", next.map_or("the end".into(), show)));
            }
        }
        ends.push(s.offset() as usize);
        after_dot = false;
    }
}

/// Merge identical pointers, and reject pairs where one could select something inside
/// (or the same as) what the other selects, since the order of such output is undefined.
pub fn check_pointers(pointers: &[Pointer]) -> std::result::Result<Vec<Pointer>, String> {
    let mut out: Vec<Pointer> = Vec::new();
    for p in pointers {
        if out.iter().any(|q| q.tokens == p.tokens) {
            continue;
        }
        if let Some(q) = out.iter().find(|q| q.covers(p) || p.covers(q)) {
            return Err(format!(
                "pointers {:?} and {:?} overlap: one may select a value inside the other's",
                q.as_str(),
                p.as_str()
            ));
        }
        out.push(p.clone());
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Scanning

/// Where scanned bytes go: kept in `buf` when `on`, discarded otherwise.
struct Out {
    buf: Vec<u8>,
    on: bool,
}

// The functions marked `inline(always)`, here and in `Scanner`, are called for nearly
// every byte or token. Left to itself, the compiler sometimes stops inlining one of them after
// an unrelated change elsewhere, and splat is then about 20% slower.
impl Out {
    fn new(on: bool) -> Self {
        Out { buf: Vec::new(), on }
    }
    #[inline(always)]
    fn push(&mut self, b: u8) {
        if self.on {
            self.buf.push(b);
        }
    }
    #[inline(always)]
    fn extend(&mut self, s: &[u8]) {
        if self.on {
            self.buf.extend_from_slice(s);
        }
    }
}

/// A buffered byte reader that keeps track of its offset in the input.
struct Scanner<R> {
    inner: R,
    buf: Box<[u8]>,
    pos: usize,
    len: usize,
    /// Offset in the input of `buf[0]`.
    base: u64,
    /// The input has ended. It must not be read again: a terminal would wait for more.
    ended: bool,
}

impl<R: Read> Scanner<R> {
    fn new(inner: R) -> Self {
        Scanner { inner, buf: vec![0; 1 << 16].into_boxed_slice(), pos: 0, len: 0, base: 0, ended: false }
    }

    fn offset(&self) -> u64 {
        self.base + self.pos as u64
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T> {
        Err(Error::Syntax { offset: self.offset(), msg: msg.into() })
    }

    /// Refill the buffer if it is used up; return false at end of input.
    #[inline(always)]
    fn fill(&mut self) -> Result<bool> {
        if self.pos < self.len {
            return Ok(true);
        }
        self.refill()
    }

    /// Replace the used-up buffer. This is rare, and is kept apart so that `fill` stays small.
    #[inline(never)]
    fn refill(&mut self) -> Result<bool> {
        self.base += self.len as u64;
        self.pos = 0;
        self.len = 0;
        if self.ended {
            return Ok(false);
        }
        loop {
            match self.inner.read(&mut self.buf) {
                Ok(n) => {
                    self.len = n;
                    self.ended = n == 0;
                    return Ok(n > 0);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    #[inline(always)]
    fn peek(&mut self) -> Result<Option<u8>> {
        Ok(if self.fill()? { Some(self.buf[self.pos]) } else { None })
    }

    /// The next byte; end of input is an error.
    #[inline(always)]
    fn next(&mut self) -> Result<u8> {
        match self.peek()? {
            Some(b) => {
                self.pos += 1;
                Ok(b)
            }
            None => self.err("unexpected end of input"),
        }
    }

    /// Skip a byte order mark. It may appear only at the very beginning of the input.
    fn skip_bom(&mut self) -> Result<()> {
        if self.peek()? == Some(0xEF) {
            for b in *b"\xEF\xBB\xBF" {
                if self.next()? != b {
                    self.pos -= 1;
                    return self.err("invalid byte order mark");
                }
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn skip_ws(&mut self) -> Result<()> {
        while self.fill()? {
            while self.pos < self.len {
                match self.buf[self.pos] {
                    b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                    _ => return Ok(()),
                }
            }
        }
        Ok(())
    }

    fn expect(&mut self, want: u8) -> Result<()> {
        let got = self.next()?;
        if got == want {
            Ok(())
        } else {
            self.pos -= 1;
            self.err(format!("expected '{}', found {}", want as char, show(got)))
        }
    }

    /// Copy a string, whose opening quote has already been consumed, to `out`.
    #[inline(always)]
    fn string(&mut self, out: &mut Out) -> Result<()> {
        out.push(b'"');
        loop {
            if !self.fill()? {
                return self.err("unterminated string");
            }
            // Copy the run of ordinary bytes in one go.
            let start = self.pos;
            while self.pos < self.len {
                match self.buf[self.pos] {
                    b'"' | b'\\' | 0..=0x1f => break,
                    _ => self.pos += 1,
                }
            }
            out.extend(&self.buf[start..self.pos]);
            if self.pos == self.len {
                continue;
            }
            match self.next()? {
                b'"' => {
                    out.push(b'"');
                    return Ok(());
                }
                b'\\' => {
                    out.push(b'\\');
                    let e = self.next()?;
                    match e {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => out.push(e),
                        b'u' => {
                            out.push(b'u');
                            for _ in 0..4 {
                                let h = self.next()?;
                                if !h.is_ascii_hexdigit() {
                                    self.pos -= 1;
                                    return self.err("invalid \\u escape");
                                }
                                out.push(h);
                            }
                        }
                        _ => {
                            self.pos -= 1;
                            return self.err(format!("invalid escape \\{}", e as char));
                        }
                    }
                }
                c => {
                    self.pos -= 1;
                    return self.err(format!("unescaped control character {}", show(c)));
                }
            }
        }
    }

    #[inline(always)]
    fn digits(&mut self, out: &mut Out) -> Result<usize> {
        let mut n = 0;
        while let Some(b @ b'0'..=b'9') = self.peek()? {
            out.push(b);
            self.pos += 1;
            n += 1;
        }
        Ok(n)
    }

    /// Copy a number to `out`, checking it against the JSON grammar.
    #[inline(always)]
    fn number(&mut self, out: &mut Out) -> Result<()> {
        if self.peek()? == Some(b'-') {
            out.push(b'-');
            self.pos += 1;
        }
        match self.peek()? {
            Some(b'0') => {
                out.push(b'0');
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.digits(out)?;
            }
            _ => return self.err("invalid number"),
        }
        if self.peek()? == Some(b'.') {
            out.push(b'.');
            self.pos += 1;
            if self.digits(out)? == 0 {
                return self.err("invalid number: no digits after '.'");
            }
        }
        if let Some(e @ (b'e' | b'E')) = self.peek()? {
            out.push(e);
            self.pos += 1;
            if let Some(s @ (b'+' | b'-')) = self.peek()? {
                out.push(s);
                self.pos += 1;
            }
            if self.digits(out)? == 0 {
                return self.err("invalid number: no digits in exponent");
            }
        }
        Ok(())
    }

    fn literal(&mut self, word: &[u8], out: &mut Out) -> Result<()> {
        for &w in word {
            if self.next()? != w {
                self.pos -= 1;
                return self.err("invalid literal");
            }
        }
        out.extend(word);
        Ok(())
    }

    /// Copy one JSON value (after any leading whitespace) to `out`, minified.
    /// Nesting is tracked with an explicit stack, so depth is not limited by
    /// the call stack.
    fn value(&mut self, out: &mut Out) -> Result<()> {
        let mut stack: Vec<u8> = Vec::new(); // b'[' or b'{'
        'value: loop {
            self.skip_ws()?;
            let c = match self.peek()? {
                Some(c) => c,
                None => return self.err("unexpected end of input: expected a value"),
            };
            match c {
                b'[' | b'{' => {
                    self.pos += 1;
                    out.push(c);
                    let close = if c == b'[' { b']' } else { b'}' };
                    self.skip_ws()?;
                    if self.peek()? == Some(close) {
                        self.pos += 1;
                        out.push(close);
                    } else {
                        stack.push(c);
                        if c == b'{' {
                            self.key(out)?;
                        }
                        continue 'value;
                    }
                }
                b'"' => {
                    self.pos += 1;
                    self.string(out)?;
                }
                b't' => self.literal(b"true", out)?,
                b'f' => self.literal(b"false", out)?,
                b'n' => self.literal(b"null", out)?,
                b'-' | b'0'..=b'9' => self.number(out)?,
                _ => return self.err(format!("expected a value, found {}", show(c))),
            }
            // A value is complete: close containers until one wants another value.
            loop {
                let Some(&top) = stack.last() else { return Ok(()) };
                self.skip_ws()?;
                let c = self.next()?;
                match (top, c) {
                    (b'[', b',') => {
                        out.push(b',');
                        continue 'value;
                    }
                    (b'{', b',') => {
                        out.push(b',');
                        self.key(out)?;
                        continue 'value;
                    }
                    (b'[', b']') | (b'{', b'}') => {
                        out.push(c);
                        stack.pop();
                    }
                    _ => {
                        self.pos -= 1;
                        let want = if top == b'[' { "',' or ']'" } else { "',' or '}'" };
                        return self.err(format!("expected {want}, found {}", show(c)));
                    }
                }
            }
        }
    }

    /// Copy an object key and its colon to `out`.
    fn key(&mut self, out: &mut Out) -> Result<()> {
        self.skip_ws()?;
        self.expect(b'"')?;
        self.string(out)?;
        self.skip_ws()?;
        self.expect(b':')?;
        out.push(b':');
        Ok(())
    }

    /// After an element or member: consume `,` (returning true) or `close` (returning false).
    fn separator(&mut self, close: u8) -> Result<bool> {
        self.skip_ws()?;
        match self.next()? {
            b',' => Ok(true),
            c if c == close => Ok(false),
            c => {
                self.pos -= 1;
                self.err(format!("expected ',' or '{}', found {}", close as char, show(c)))
            }
        }
    }

    /// If the next non-blank byte is `close`, consume it and return true.
    fn empty(&mut self, close: u8) -> Result<bool> {
        self.skip_ws()?;
        if self.peek()? == Some(close) {
            self.pos += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

fn show(b: u8) -> String {
    if b.is_ascii_graphic() {
        format!("'{}'", b as char)
    } else {
        format!("byte 0x{b:02x}")
    }
}

/// Decode a JSON string, given with its quotes and escapes as it appeared in valid input,
/// to its UTF-8 bytes. A lone surrogate becomes U+FFFD.
fn decode_string(raw: &[u8]) -> Vec<u8> {
    let s = &raw[1..raw.len() - 1];
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    let hex4 = |b: &[u8]| -> u32 {
        b.iter().fold(0, |acc, &h| acc * 16 + (h as char).to_digit(16).unwrap_or(0))
    };
    while i < s.len() {
        if s[i] != b'\\' {
            out.push(s[i]);
            i += 1;
            continue;
        }
        let e = s[i + 1];
        i += 2;
        let c = match e {
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let hi = hex4(&s[i..i + 4]);
                i += 4;
                let cp = if (0xD800..0xDC00).contains(&hi)
                    && s.get(i) == Some(&b'\\')
                    && s.get(i + 1) == Some(&b'u')
                    && s.len() >= i + 6
                {
                    let lo = hex4(&s[i + 2..i + 6]);
                    if (0xDC00..0xE000).contains(&lo) {
                        i += 6;
                        0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                    } else {
                        hi
                    }
                } else {
                    hi
                };
                char::from_u32(cp).unwrap_or('\u{FFFD}')
            }
            other => other as char, // '"', '\\', '/'
        };
        let mut b = [0; 4];
        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// Splatting

struct Splatter<'w, R, W> {
    s: Scanner<R>,
    w: &'w mut W,
    options: Options,
    item: Out,
    /// `item` holds a scalar that has not been written yet.
    pending: bool,
    /// The array or object last splatted was empty.
    empty: bool,
    key: Out,
    skip: Out,
    /// If paths are wanted, the path to the value at hand, except that the `]` of an array
    /// path is missing.
    path: Vec<u8>,
    report: Report,
}

/// Add an object's key, as in the source, to a path.
fn add_key(path: &mut Vec<u8>, key: &[u8], array_path: bool) {
    if array_path {
        add_comma(path);
        path.extend_from_slice(key);
        return;
    }
    path.push(b'.');
    let name = &key[1..key.len() - 1];
    let plain = name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
        && name.first().is_some_and(|c| !c.is_ascii_digit());
    path.extend_from_slice(if plain { name } else { key });
}

/// Add an array index to a path.
fn add_index(path: &mut Vec<u8>, i: impl fmt::Display, array_path: bool) {
    // Writing to memory cannot fail.
    let _ = if array_path {
        add_comma(path);
        write!(path, "{i}")
    } else {
        write!(path, "{}[{i}]", if path.is_empty() { "." } else { "" })
    };
}

/// Add a comma to an array path, unless this is its beginning.
fn add_comma(path: &mut Vec<u8>) {
    if path.last() != Some(&b'[') {
        path.push(b',');
    }
}

impl<R: Read, W: Write> Splatter<'_, R, W> {
    /// Splat every value in the input.
    fn run(&mut self, pointers: &[Pointer]) -> Result<()> {
        let active: Active =
            pointers.iter().enumerate().map(|(id, pointer)| Step { pointer, id, depth: 0 }).collect();
        self.s.skip_bom()?;
        loop {
            self.s.skip_ws()?;
            let Some(first) = self.s.peek()? else {
                return Ok(());
            };
            self.report.values += 1;
            self.walk(&active)?;
            // A top-level number or literal must not run into another: `truefalse`, `01`.
            if first == b'-' || first.is_ascii_alphanumeric() {
                if let Some(c) = self.s.peek()? {
                    if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.') {
                        return self.s.err(format!("expected whitespace after a top-level value, found {}", show(c)));
                    }
                }
            }
            self.write_pending()?;
        }
    }

    /// Splat the value that starts here: an array's elements, an object's members;
    /// a scalar is checked, and left for `write_pending` if scalars are wanted. An item is
    /// written only when the `,` or bracket after it has been seen: until then, `12` might be
    /// a truncated `123`.
    fn here(&mut self) -> Result<()> {
        let keys_only = self.options.mode == ObjectMode::Keys;
        let array_path = self.options.mode == ObjectMode::ArrayPaths;
        let paths = self.options.mode.with_paths();
        match self.s.peek()? {
            Some(b'[') if keys_only => self.s.value(&mut self.skip),
            Some(b'[') => {
                self.s.pos += 1;
                if self.s.empty(b']')? {
                    self.empty = true;
                    return Ok(());
                }
                for i in 0u64.. {
                    self.item.buf.clear();
                    if paths {
                        self.item.buf.extend_from_slice(&self.path);
                        add_index(&mut self.item.buf, i, array_path);
                        self.end_path(array_path);
                    }
                    self.s.value(&mut self.item)?;
                    self.item.buf.push(b'\n');
                    let more = self.s.separator(b']')?;
                    self.w.write_all(&self.item.buf)?;
                    self.report.items += 1;
                    if !more {
                        break;
                    }
                }
                Ok(())
            }
            Some(b'{') => {
                self.s.pos += 1;
                if self.s.empty(b'}')? {
                    self.empty = true;
                    return Ok(());
                }
                let single = self.options.mode == ObjectMode::Singleton;
                loop {
                    self.item.buf.clear();
                    if single {
                        self.item.buf.push(b'{');
                    }
                    self.s.skip_ws()?;
                    self.s.expect(b'"')?;
                    if paths {
                        self.key.buf.clear();
                        self.s.string(&mut self.key)?;
                        self.item.buf.extend_from_slice(&self.path);
                        add_key(&mut self.item.buf, &self.key.buf, array_path);
                        self.end_path(array_path);
                    } else {
                        self.s.string(&mut self.item)?;
                        self.item.buf.push(if single { b':' } else { b'\n' });
                    }
                    self.s.skip_ws()?;
                    self.s.expect(b':')?;
                    if keys_only {
                        self.s.value(&mut self.skip)?;
                    } else {
                        self.s.value(&mut self.item)?;
                        if single {
                            self.item.buf.push(b'}');
                        }
                        self.item.buf.push(b'\n');
                    }
                    let more = self.s.separator(b'}')?;
                    self.w.write_all(&self.item.buf)?;
                    self.report.items += 1;
                    if !more {
                        return Ok(());
                    }
                }
            }
            _ if self.options.scalars => {
                self.item.buf.clear();
                if paths {
                    self.item.buf.extend_from_slice(if self.path.is_empty() { b"." } else { &self.path });
                    self.end_path(array_path);
                }
                self.s.value(&mut self.item)?;
                self.item.buf.push(b'\n');
                self.pending = true;
                Ok(())
            }
            _ => self.s.value(&mut self.skip),
        }
    }

    /// Write the array or object that starts here as entries, `{"key":key,"value":value}`. This
    /// is kept apart from `here`, so as not to slow down the other modes.
    #[inline(never)]
    fn entries(&mut self, array: bool) -> Result<()> {
        let close = if array { b']' } else { b'}' };
        self.s.pos += 1;
        if self.s.empty(close)? {
            self.empty = true;
            return Ok(());
        }
        for i in 0u64.. {
            self.item.buf.clear();
            self.item.buf.extend_from_slice(b"{\"key\":");
            if array {
                self.item.buf.extend_from_slice(i.to_string().as_bytes());
            } else {
                self.s.skip_ws()?;
                self.s.expect(b'"')?;
                self.s.string(&mut self.item)?;
                self.s.skip_ws()?;
                self.s.expect(b':')?;
            }
            self.item.buf.extend_from_slice(b",\"value\":");
            self.s.value(&mut self.item)?;
            self.item.buf.extend_from_slice(b"}\n");
            let more = self.s.separator(close)?;
            self.w.write_all(&self.item.buf)?;
            self.report.items += 1;
            if !more {
                break;
            }
        }
        Ok(())
    }

    /// Write the elements of the array that starts here as CSV or TSV rows. This is kept apart
    /// from `here`, so as not to slow down the other modes.
    #[inline(never)]
    fn rows(&mut self, tsv: bool) -> Result<()> {
        self.s.expect(b'[')?;
        if self.s.empty(b']')? {
            self.empty = true;
            return Ok(());
        }
        loop {
            self.item.buf.clear();
            let length = self.row(tsv)?;
            self.item.buf.push(b'\n');
            let more = self.s.separator(b']')?;
            self.w.write_all(&self.item.buf)?;
            self.note_length(length);
            self.report.items += 1;
            if !more {
                return Ok(());
            }
        }
    }

    /// Report that what starts here is not what `--csv` or `--tsv` can write.
    #[cold]
    #[inline(never)]
    fn not_rows<T>(&mut self, tsv: bool) -> Result<T> {
        let found = match self.s.peek()? {
            Some(b'{') => "an object",
            Some(b'"') => "a string",
            Some(b'-' | b'0'..=b'9') => "a number",
            Some(b't') => "true",
            Some(b'f') => "false",
            Some(b'n') => "null",
            _ => {
                self.s.value(&mut self.skip)?; // reports a syntax error
                unreachable!("no JSON value begins like this");
            }
        };
        let option = if tsv { "--tsv" } else { "--csv" };
        self.s.err(format!("{option} expects an array of arrays, but found {found}"))
    }

    /// Note the length of a row that has just been written, but not yet counted.
    fn note_length(&mut self, length: u64) {
        let r = &mut self.report;
        if r.items == 0 {
            r.first_length = length;
        } else if length != r.first_length {
            r.ragged += 1;
            if r.ragged == 1 {
                r.first_ragged = r.items + 1;
            }
        }
    }

    /// Turn the array that starts here into a CSV or TSV row in `item`, without the line break,
    /// and return how many values it has.
    fn row(&mut self, tsv: bool) -> Result<u64> {
        self.s.skip_ws()?;
        if self.s.peek()? != Some(b'[') {
            return self.not_rows(tsv);
        }
        let add = if tsv { escape } else { quote };
        self.s.pos += 1;
        if self.s.empty(b']')? {
            return Ok(0);
        }
        let mut length = 0;
        loop {
            length += 1;
            self.s.skip_ws()?;
            match self.s.peek()? {
                Some(b'"') => {
                    self.s.pos += 1;
                    self.key.buf.clear();
                    self.s.string(&mut self.key)?;
                    let string = &self.key.buf;
                    if string.contains(&b'\\') {
                        add(&mut self.item.buf, &decode_string(string));
                    } else if tsv {
                        self.item.buf.extend_from_slice(&string[1..string.len() - 1]);
                    } else {
                        self.item.buf.extend_from_slice(string); // it contains no quotes
                    }
                }
                Some(b'[' | b'{') => {
                    self.key.buf.clear();
                    self.s.value(&mut self.key)?;
                    add(&mut self.item.buf, &self.key.buf);
                }
                Some(b'n') => {
                    self.s.value(&mut self.skip)?;
                    if tsv {
                        self.item.buf.extend_from_slice(b"\\N");
                    }
                }
                _ => self.s.value(&mut self.item)?,
            }
            if !self.s.separator(b']')? {
                return Ok(length);
            }
            self.item.buf.push(if tsv { b'\t' } else { b',' });
        }
    }

    /// Complete the path at the beginning of `item`. The value comes next.
    fn end_path(&mut self, array_path: bool) {
        self.item.buf.extend_from_slice(if array_path { b"]\t" } else { b"\t" });
    }

    /// Write the scalar left by `here`, if any, now that what follows it has been checked.
    fn write_pending(&mut self) -> Result<()> {
        if self.pending {
            self.pending = false;
            self.w.write_all(&self.item.buf)?;
            self.report.items += 1;
        }
        Ok(())
    }

    /// Walk the value that starts here, following the pointers in `active`. Values no
    /// pointer leads into are skipped.
    /// Like `Scanner::value`, this uses an explicit stack, so that neither deep input nor a
    /// long pointer can overflow the call stack.
    fn walk<'p>(&mut self, active: &[Step<'p>]) -> Result<()> {
        let array_path = self.options.mode == ObjectMode::ArrayPaths;
        let paths = self.options.mode.with_paths();
        self.path.clear();
        if array_path {
            self.path.push(b'[');
        }
        let mut stack: Vec<Frame<'p>> = Vec::new();
        if let Some(frame) = self.enter(active.to_vec())? {
            stack.push(frame);
        }
        'child: while let Some(frame) = stack.last_mut() {
            // Here an element or member of `frame` begins.
            self.path.truncate(frame.path);
            let next: Active<'p> = if frame.close == b']' {
                let i = frame.index;
                frame.index += 1;
                if paths {
                    add_index(&mut self.path, i, array_path);
                }
                advance(&frame.active, |t| t.matches_index(i))
            } else {
                self.s.skip_ws()?;
                self.s.expect(b'"')?;
                self.key.buf.clear();
                self.s.string(&mut self.key)?;
                let name = decode_string(&self.key.buf);
                if paths {
                    add_key(&mut self.path, &self.key.buf, array_path);
                }
                self.s.skip_ws()?;
                self.s.expect(b':')?;
                advance(&frame.active, |t| t.key.as_ref() == Some(&name))
            };
            if next.is_empty() {
                self.s.value(&mut self.skip)?;
            } else if let Some(inner) = self.enter(next)? {
                stack.push(inner);
                continue 'child;
            }
            // A value is complete: close containers until one has another child.
            while let Some(frame) = stack.last() {
                let more = self.s.separator(frame.close)?;
                self.write_pending()?;
                if more {
                    continue 'child;
                }
                stack.pop();
            }
        }
        Ok(())
    }

    /// Splat the value that starts here with the byte `first`, which pointer `id` selected.
    fn selected(&mut self, id: usize, first: Option<u8>) -> Result<()> {
        let selected = &mut self.report.selected[id];
        match first {
            Some(b'[') => selected.arrays += 1,
            Some(b'{') => selected.objects += 1,
            _ => {
                selected.scalars += 1;
                return self.here();
            }
        }
        self.empty = false;
        match self.options.mode {
            ObjectMode::Entries => self.entries(first == Some(b'['))?,
            ObjectMode::Csv | ObjectMode::Tsv if first == Some(b'{') => {
                return self.not_rows(self.options.mode == ObjectMode::Tsv);
            }
            ObjectMode::Csv => self.rows(false)?,
            ObjectMode::Tsv => self.rows(true)?,
            _ => self.here()?,
        }
        self.report.selected[id].empty += u64::from(self.empty);
        Ok(())
    }

    /// Begin the value that starts here. If it is a non-empty container that some pointer
    /// leads further into, consume its opening bracket and return a frame for it;
    /// otherwise consume the whole value, splatting it if a pointer selects it.
    fn enter<'p>(&mut self, active: Active<'p>) -> Result<Option<Frame<'p>>> {
        self.s.skip_ws()?;
        let first = self.s.peek()?;
        for step in &active {
            self.report.selected[step.id].reach(step.depth, first);
        }
        if let Some(step) = active.iter().find(|step| step.depth == step.pointer.tokens.len()) {
            // check_pointers ensures no other pointer continues into this value
            return self.selected(step.id, first).map(|()| None);
        }
        let close = match first {
            Some(b'[') => b']',
            Some(b'{') => b'}',
            _ => {
                // a scalar: no pointer can go further into it
                self.s.value(&mut self.skip)?;
                return Ok(None);
            }
        };
        self.s.pos += 1;
        if self.s.empty(close)? {
            return Ok(None);
        }
        Ok(Some(Frame { active, close, index: 0, path: self.path.len() }))
    }
}

/// Pointers being followed, each with the number of its tokens matched so far.
/// A pointer, its position among the pointers given, and how many of its tokens have been
/// matched so far.
#[derive(Clone, Copy)]
struct Step<'p> {
    pointer: &'p Pointer,
    id: usize,
    depth: usize,
}

type Active<'p> = Vec<Step<'p>>;

/// A container that `walk` is inside.
struct Frame<'p> {
    active: Active<'p>,
    /// The bracket that ends it: `]` or `}`.
    close: u8,
    /// The index of the next element, for an array.
    index: usize,
    /// How much of `Splatter::path` leads to this container.
    path: usize,
}

/// The pointers in `active` whose next token satisfies `matches`, moved past that token.
fn advance<'p>(active: &[Step<'p>], matches: impl Fn(&Token) -> bool) -> Active<'p> {
    active
        .iter()
        .filter(|step| matches(&step.pointer.tokens[step.depth]))
        .map(|step| Step { depth: step.depth + 1, ..*step })
        .collect()
}

/// Splat every top-level value in `input` to `output`, one item per line.
///
/// * array: each element, or nothing if the mode is [`ObjectMode::Keys`];
/// * object: each member, as the [`ObjectMode`] says;
/// * anything else (a scalar): the scalar itself if [`Options::scalars`] is set; otherwise
///   it is checked and skipped.
///
/// A UTF-8 byte order mark at the beginning of the input is skipped.
/// Items before a syntax error have already been written when it is reported.
pub fn splat<R: Read, W: Write>(input: R, output: &mut W, options: impl Into<Options>) -> Result<()> {
    splat_at(input, output, options, &[Pointer::root()])
}

/// Like [`splat`], but splat the values that `pointers` select within each top-level value,
/// in the order they occur in the input. A pointer that selects nothing produces nothing.
/// `pointers` should first be checked with [`check_pointers`].
pub fn splat_at<R: Read, W: Write>(
    input: R,
    output: &mut W,
    options: impl Into<Options>,
    pointers: &[Pointer],
) -> Result<()> {
    splat_report(input, output, options, pointers, &mut Report::default())
}

/// The same as [`splat_at`], but say in `report`, which is overwritten, what was done. After
/// an error, that is what was done up to then.
pub fn splat_report<R: Read, W: Write>(
    input: R,
    output: &mut W,
    options: impl Into<Options>,
    pointers: &[Pointer],
    report: &mut Report,
) -> Result<()> {
    let mut sp = Splatter {
        s: Scanner::new(input),
        w: output,
        options: options.into(),
        item: Out::new(true),
        pending: false,
        empty: false,
        key: Out::new(true),
        skip: Out::new(false),
        path: Vec::new(),
        report: Report { selected: vec![Selected::default(); pointers.len()], ..Report::default() },
    };
    let result = sp.run(pointers);
    *report = sp.report;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(input: &str, mode: ObjectMode) -> std::result::Result<String, String> {
        let mut out = Vec::new();
        match splat(input.as_bytes(), &mut out, mode) {
            Ok(()) => Ok(String::from_utf8(out).unwrap()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn ok(input: &str) -> String {
        run(input, ObjectMode::Singleton).unwrap()
    }
    fn at(input: &str, ptrs: &[&str]) -> String {
        let ps: Vec<Pointer> = ptrs.iter().map(|p| Pointer::parse(p).unwrap()).collect();
        let ps = check_pointers(&ps).unwrap();
        let mut out = Vec::new();
        splat_at(input.as_bytes(), &mut out, ObjectMode::Singleton, &ps).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn arrays() {
        assert_eq!(ok("[1, \"a\", [2, 3], {\"b\": null}]"), "1\n\"a\"\n[2,3]\n{\"b\":null}\n");
        assert_eq!(ok("[]"), "");
        assert_eq!(ok(" [ ] "), "");
        assert_eq!(ok("[[]]"), "[]\n");
    }

    #[test]
    fn pretty_printed_items_become_one_line() {
        assert_eq!(ok("[\n  {\n    \"a\" : [ 1 ,\n 2 ]\n  }\n]\n"), "{\"a\":[1,2]}\n");
    }

    #[test]
    fn objects() {
        assert_eq!(ok("{\"a\":1, \"b\":[2]}"), "{\"a\":1}\n{\"b\":[2]}\n");
        assert_eq!(run("{\"a\":1, \"b\":[2]}", ObjectMode::KeyValue).unwrap(), "\"a\"\n1\n\"b\"\n[2]\n");
        assert_eq!(ok("{}"), "");
    }

    #[test]
    fn lossless() {
        // numbers, escapes and duplicate keys are copied as written
        let s = "[100000000000000000000000000001, 1.50e+10, -0.0, \"\\u00e9\\n\\/\", {\"a\":1,\"a\":2}]";
        assert_eq!(
            ok(s),
            "100000000000000000000000000001\n1.50e+10\n-0.0\n\"\\u00e9\\n\\/\"\n{\"a\":1,\"a\":2}\n"
        );
        assert_eq!(ok("{\"a\":1,\"a\":2}"), "{\"a\":1}\n{\"a\":2}\n");
    }

    #[test]
    fn utf8_and_spaces_in_strings_kept() {
        assert_eq!(ok("[\"é  ü\"]"), "\"é  ü\"\n");
    }

    #[test]
    fn several_top_level_values_and_scalars() {
        assert_eq!(ok("[1] 7 \"x\" null {\"k\":true}\n[2,3]"), "1\n{\"k\":true}\n2\n3\n");
    }

    #[test]
    fn deep_nesting() {
        let n = 100_000;
        let s = format!("[{}{}]", "[".repeat(n), "]".repeat(n));
        assert_eq!(ok(&s).len(), 2 * n + 1);
    }

    #[test]
    fn long_pointer_does_not_overflow_the_stack() {
        let n = 200_000;
        let doc = format!("{}[1]{}", "[".repeat(n), "]".repeat(n));
        assert_eq!(at(&doc, &[&"/0".repeat(n)]), "1\n");
    }

    #[test]
    fn byte_order_mark() {
        assert_eq!(ok("\u{feff}[1] [2]"), "1\n2\n");
        assert_eq!(ok("\u{feff}"), "");
        // it counts towards offsets, and is not allowed anywhere else
        for (bad, error) in [
            ("\u{feff}[x]", "expected a value, found 'x' at byte 4"),
            ("\u{feff}\u{feff}[1]", "expected a value, found byte 0xef at byte 3"),
            (" \u{feff}[1]", "expected a value, found byte 0xef at byte 1"),
            ("\u{fec0}[1]", "invalid byte order mark at byte 2"), // EF BB 80
        ] {
            assert_eq!(run(bad, ObjectMode::Singleton).unwrap_err(), error, "{bad:?}");
        }
    }

    #[test]
    fn error_offsets() {
        // each case: text, and the offset of the offending byte
        for (bad, offset) in [
            ("[1 2]", 3), ("{\"a\" 1}", 5), ("{1:2}", 1), ("[tru]", 4), ("[\"\\x\"]", 3),
            ("[\"\\u12g4\"]", 6), ("[\"a\u{1}\"]", 3), ("[1.]", 3), ("{\"a\":1 2}", 7), ("[1", 2),
            ("truefalse", 4), ("[[1 2]]", 4),
        ] {
            // alone, and beyond the first buffer
            for before in ["".to_string(), "[\"abc\"]\n".repeat(10_000)] {
                let e = run(&(before.clone() + bad), ObjectMode::Singleton).unwrap_err();
                let want = format!(" at byte {}", before.len() + offset);
                assert!(e.ends_with(&want), "{bad:?}: {e}, expected{want}");
            }
        }
    }

    #[test]
    fn errors() {
        for bad in [
            "[1,]", "[1 2]", "{\"a\" 1}", "{\"a\":1,}", "[01]", "[1.]", "[1e]", "[-]", "[tru]",
            "[\"a]", "[\"\\x\"]", "[\"\\u12g4\"]", "[\"a\u{1}\"]", "[1", "{\"a\":", "{1:2}", "]",
        ] {
            assert!(run(bad, ObjectMode::Singleton).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn items_before_an_error_are_written() {
        let mut out = Vec::new();
        let e = splat(&b"[1, 2, x]"[..], &mut out, ObjectMode::Singleton).unwrap_err();
        assert_eq!(out, b"1\n2\n");
        assert_eq!(e.to_string(), "expected a value, found 'x' at byte 7");
    }

    #[test]
    fn tiny_reads() {
        // a reader returning one byte at a time exercises the buffer refills
        struct OneByte<'a>(&'a [u8]);
        impl Read for OneByte<'_> {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() || b.is_empty() {
                    return Ok(0);
                }
                b[0] = self.0[0];
                self.0 = &self.0[1..];
                Ok(1)
            }
        }
        let s = "{\"x\":[{\"k\" : \"v\\\"w\"}, -12.5e-3, [true,false,null]]}";
        let ps = [Pointer::parse("/x").unwrap()];
        let mut out = Vec::new();
        splat_at(OneByte(s.as_bytes()), &mut out, ObjectMode::Singleton, &ps).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "{\"k\":\"v\\\"w\"}\n-12.5e-3\n[true,false,null]\n");
    }

    // ---- pointers ----

    #[test]
    fn pointer_parsing() {
        assert!(Pointer::parse("").unwrap().tokens.is_empty());
        let p = Pointer::parse("/a~1b/~0c/0/01/-/").unwrap();
        let t: Vec<&[u8]> = p.tokens.iter().map(|t| t.key.as_deref().unwrap()).collect();
        assert_eq!(t, [&b"a/b"[..], b"~c", b"0", b"01", b"-", b""]);
        assert_eq!(p.tokens[2].elements, Elements::One(0));
        assert_eq!(p.tokens[3].elements, Elements::None); // leading zero: not an index
        for bad in ["a", "features", "/a~2", "/a~"] {
            assert!(Pointer::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn jq_path_parsing() {
        let tokens = |s: &str| Pointer::parse(s).unwrap().tokens;
        let key = |s: &str| Token::key(s.into());
        let at = |elements| Token { key: None, elements };
        assert_eq!(tokens("."), []);
        assert_eq!(tokens("._a1.B"), [key("_a1"), key("B")]);
        let want = [key("a"), at(Elements::All), key("b/~\"\u{e9}"), at(Elements::One(10)), at(Elements::One(0))];
        assert_eq!(tokens(r#".a[]."b/~\"\u00e9"[10][0]"#), want);
        assert_eq!(tokens(r#".["a"].[].["b\/~\"é"].[10].[0]"#), want);
        assert_eq!(tokens(".[99999999999999999999999]"), [at(Elements::None)]); // selects nothing
        for bad in [
            "..", ".a.", ".a..b", ". a", ".a ", ".a b", ".a|.b", ".a-b", ".é", ".1", ".-", ".a?", ".a/b", ".[",
            ".[]]", ".[0", ".[01]", ".[00]", ".[-1]", ".[1.5]", ".[0:2]", ".[a]", ".[ 0]", ".[\"a\"", ".\"a", ".\"\\(1)\"",
            ".a\"b\"", ".\"a\"b", ".[]a", "a.b", "[0]", "\"a\"", " .a", "$.a",
        ] {
            assert!(Pointer::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn jq_path_tokens_depend_on_the_type() {
        assert_eq!(at("[[1],[2]]", &[".[]"]), "1\n2\n");
        assert_eq!(at("[[1],[2]]", &[".[1]"]), "2\n");
        assert_eq!(at("[[1],[2]]", &[".\"1\""]), "");
        assert_eq!(at("[[1],[2]]", &[".\"-\""]), "");
        let doc = "{\"-\":[1],\"0\":[2],\"\":[3]}";
        assert_eq!(at(doc, &[".[]"]), "");
        assert_eq!(at(doc, &[".[0]"]), "");
        assert_eq!(at(doc, &[".\"-\""]), "1\n");
        assert_eq!(at(doc, &[".\"0\""]), "2\n");
        assert_eq!(at(doc, &[".\"\""]), "3\n");
    }

    fn report(input: &str, pointers: &[&str]) -> (Report, Vec<Pointer>) {
        let ps: Vec<Pointer> = pointers.iter().map(|p| Pointer::parse(p).unwrap()).collect();
        let mut report = Report::default();
        let _ = splat_report(input.as_bytes(), &mut Vec::new(), ObjectMode::Singleton, &ps, &mut report);
        (report, ps)
    }

    #[test]
    fn report_counts() {
        let (r, _) = report("[[1,2],{\"a\":3},[],{},4,5,6] {\"x\":[7]} 8", &[".[]", ".x"]);
        assert_eq!((r.values, r.items), (3, 4));
        let counts = |s: &Selected| (s.arrays, s.objects, s.scalars, s.empty);
        assert_eq!(counts(&r.selected[0]), (2, 2, 3, 2));
        assert_eq!(counts(&r.selected[1]), (1, 0, 0, 0));
        // up to an error
        let (r, _) = report("[1,2] [3,4", &["."]);
        assert_eq!((r.values, r.items, r.selected[0].arrays), (2, 3, 2));
        assert_eq!(report(" ", &["."]).0.values, 0);
    }

    #[test]
    fn why_nothing() {
        let doc = r#"{"a":{"b":5},"e":[],"m":[{"t":"x"},{"t":[7]},[8]],"b c":{}}"#;
        let why = |p: &str| {
            let (r, ps) = report(doc, &[p]);
            r.selected[0].why_nothing(&ps[0])
        };
        for selects in [".", "", ".a.b", ".e", ".m[]", "/m/-/t", ".m[1].t[0]"] {
            assert_eq!(why(selects), None, "{selects}");
        }
        for (p, reason) in [
            (".x.y", "found an object at the top level, but nothing at .x"),
            ("/x/y", "found an object at the top level, but nothing at /x"),
            (".a[]", "found an object at .a, but nothing at .a[]"),
            (".a.b.c.d", "found a scalar at .a.b, but nothing at .a.b.c"),
            (".e.[].z", "found an array at .e, but nothing at .e.[]"),
            (".m[10].t", "found an array at .m, but nothing at .m[10]"),
            ("/m/-/u/0", "found an array and an object at /m/-, but nothing at /m/-/u"),
            (".m[].t.z", "found an array and a scalar at .m[].t, but nothing at .m[].t.z"),
            (r#"."b c"["d\"."].e"#, r#"found an object at ."b c", but nothing at ."b c"["d\"."]"#),
            ("/b c/~1~0/e", "found an object at /b c, but nothing at /b c/~1~0"),
        ] {
            assert_eq!(why(p).as_deref(), Some(reason), "{p}");
        }
        assert_eq!(report("", &[".a"]).0.selected[0].why_nothing(&Pointer::parse(".a").unwrap()), None);
    }

    #[test]
    fn overlapping_jq_paths() {
        let check = |a: &str, b: &str| check_pointers(&[Pointer::parse(a).unwrap(), Pointer::parse(b).unwrap()]);
        for (a, b) in [(".", ".a"), (".a", ".a.b"), (".[]", ".[0]"), (".[].x", ".[0].x"), (".[0]", "/0"), (".[]", "/0"), (".\"-\"", "/-")] {
            assert!(check(a, b).is_err(), "{a} {b}");
            assert!(check(b, a).is_err(), "{b} {a}");
        }
        for (a, b) in [(".a", ".b"), (".[0]", ".[1]"), (".[0]", ".\"0\""), (".[]", ".\"-\""), (".[].x", ".[0].y"), (".[]", "/x")] {
            assert_eq!(check(a, b).unwrap().len(), 2, "{a} {b}");
        }
        for (a, b) in [(".a", ".[\"a\"]"), (".", ""), (".a[0]", ".a.[0]"), (".a", "/a")] {
            assert_eq!(check(a, b).unwrap().len(), 1, "{a} {b}");
        }
    }

    #[test]
    fn pointer_to_member_and_index() {
        let doc = "{\"type\":\"X\",\"features\":[{\"n\":1},{\"n\":2}],\"z\":[9]}";
        assert_eq!(at(doc, &["/features"]), "{\"n\":1}\n{\"n\":2}\n");
        assert_eq!(at(doc, &["/features/1"]), "{\"n\":2}\n");
        assert_eq!(at(doc, &[""]), ok(doc));
    }

    #[test]
    fn dash_means_every_element() {
        assert_eq!(at("[1,[2,3]]", &["/-"]), "2\n3\n"); // 1 is a scalar: skipped
        assert_eq!(at("[{\"a\":[1]},{\"a\":[2,3]},{\"b\":[4]}]", &["/-/a"]), "1\n2\n3\n");
        // in an object, "-" is an ordinary key
        assert_eq!(at("{\"-\":[5],\"x\":[6]}", &["/-"]), "5\n");
    }

    #[test]
    fn all_duplicate_keys_followed() {
        assert_eq!(at("{\"a\":[1],\"b\":[0],\"a\":[2]}", &["/a"]), "1\n2\n");
    }

    #[test]
    fn nothing_comes_from_nothing() {
        assert_eq!(at("{\"a\":[1]}", &["/b"]), "");
        assert_eq!(at("[1,2]", &["/5"]), "");
        assert_eq!(at("{\"a\":[1]}", &["/a/0/x"]), ""); // through a scalar
        assert_eq!(at("{\"a\":3}", &["/a"]), ""); // target is a scalar
    }

    #[test]
    fn keys_compared_after_decoding_escapes() {
        assert_eq!(at("{\"a\\/b\":[1],\"\\u0041\":[2]}", &["/a~1b"]), "1\n");
        assert_eq!(at("{\"\\u0041\":[2]}", &["/A"]), "2\n");
        assert_eq!(at("{\"\\ud83d\\ude00\":[3]}", &["/\u{1F600}"]), "3\n");
        assert_eq!(at("{\"\\ud83d\\ude00\\u0041b\":[4]}", &["/\u{1F600}Ab"]), "4\n");
        assert_eq!(at("{\"\\ud83d\\u0041\":[5]}", &["/\u{FFFD}A"]), "5\n");
    }

    #[test]
    fn several_pointers_in_document_order() {
        let doc = "{\"b\":[1,2],\"a\":{\"x\":3},\"c\":[4]}";
        assert_eq!(at(doc, &["/c", "/b", "/a"]), "1\n2\n{\"x\":3}\n4\n");
        assert_eq!(at(doc, &["/b", "/b"]), "1\n2\n"); // identical pointers merged
    }

    #[test]
    fn overlapping_pointers_rejected() {
        let p = |s: &str| Pointer::parse(s).unwrap();
        assert!(check_pointers(&[p("/a"), p("/a/b")]).is_err());
        assert!(check_pointers(&[p("/-/x"), p("/0/x")]).is_err());
        assert!(check_pointers(&[p(""), p("/a")]).is_err());
        assert!(check_pointers(&[p("/a"), p("/b")]).is_ok());
        assert!(check_pointers(&[p("/-/x"), p("/0/y")]).is_ok());
        assert!(check_pointers(&[p("/-"), p("/x")]).is_ok()); // "-" vs a non-index key
    }

    #[test]
    fn skipped_values_still_validated() {
        let ps = [Pointer::parse("/b").unwrap()];
        let mut out = Vec::new();
        assert!(splat_at(&b"{\"a\":[1,],\"b\":[2]}"[..], &mut out, ObjectMode::Singleton, &ps).is_err());
    }

    #[test]
    fn several_documents_each_followed() {
        assert_eq!(at("{\"a\":[1]} {\"a\":[2]} [3]", &["/a"]), "1\n2\n");
    }
}
