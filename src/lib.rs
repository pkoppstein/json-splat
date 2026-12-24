//! json-splat: stream the top-level items of JSON arrays and objects.
//!
//! The input is never parsed into a tree. A byte scanner checks the JSON
//! grammar, finds where each item starts and ends, and copies the item's
//! bytes to the output with insignificant whitespace removed. Numbers,
//! string escapes and duplicate keys therefore come through exactly as
//! written, and memory use is about one item plus the read buffer.

use std::fmt;
use std::io::{self, Read, Write};

/// How the members of a top-level object are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectMode {
    /// One singleton object per member: `{"key":value}`.
    Singleton,
    /// Two lines per member: the key, then the value.
    KeyValue,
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

/// A buffered byte reader that keeps track of its offset in the input.
struct Scanner<R> {
    inner: R,
    buf: Box<[u8]>,
    pos: usize,
    len: usize,
    /// Offset in the input of `buf[0]`.
    base: u64,
}

impl<R: Read> Scanner<R> {
    fn new(inner: R) -> Self {
        Scanner { inner, buf: vec![0; 1 << 16].into_boxed_slice(), pos: 0, len: 0, base: 0 }
    }

    fn offset(&self) -> u64 {
        self.base + self.pos as u64
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T> {
        Err(Error::Syntax { offset: self.offset(), msg: msg.into() })
    }

    /// Refill the buffer if it is used up; return false at end of input.
    fn fill(&mut self) -> Result<bool> {
        if self.pos < self.len {
            return Ok(true);
        }
        self.base += self.len as u64;
        self.pos = 0;
        self.len = 0;
        loop {
            match self.inner.read(&mut self.buf) {
                Ok(n) => {
                    self.len = n;
                    return Ok(n > 0);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn peek(&mut self) -> Result<Option<u8>> {
        Ok(if self.fill()? { Some(self.buf[self.pos]) } else { None })
    }

    /// The next byte; end of input is an error.
    fn next(&mut self) -> Result<u8> {
        match self.peek()? {
            Some(b) => {
                self.pos += 1;
                Ok(b)
            }
            None => self.err("unexpected end of input"),
        }
    }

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
    fn string(&mut self, out: &mut Vec<u8>) -> Result<()> {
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
            out.extend_from_slice(&self.buf[start..self.pos]);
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

    fn digits(&mut self, out: &mut Vec<u8>) -> Result<usize> {
        let mut n = 0;
        while let Some(b @ b'0'..=b'9') = self.peek()? {
            out.push(b);
            self.pos += 1;
            n += 1;
        }
        Ok(n)
    }

    /// Copy a number to `out`, checking it against the JSON grammar.
    fn number(&mut self, out: &mut Vec<u8>) -> Result<()> {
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

    fn literal(&mut self, word: &[u8], out: &mut Vec<u8>) -> Result<()> {
        for &w in word {
            if self.next()? != w {
                self.pos -= 1;
                return self.err("invalid literal");
            }
        }
        out.extend_from_slice(word);
        Ok(())
    }

    /// Copy one JSON value (after any leading whitespace) to `out`, minified.
    /// Nesting is tracked with an explicit stack, so depth is not limited by
    /// the call stack.
    fn value(&mut self, out: &mut Vec<u8>) -> Result<()> {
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
    fn key(&mut self, out: &mut Vec<u8>) -> Result<()> {
        self.skip_ws()?;
        self.expect(b'"')?;
        self.string(out)?;
        self.skip_ws()?;
        self.expect(b':')?;
        out.push(b':');
        Ok(())
    }
}

fn show(b: u8) -> String {
    if b.is_ascii_graphic() {
        format!("'{}'", b as char)
    } else {
        format!("byte 0x{b:02x}")
    }
}

/// Splat every top-level value in `input` to `output`, one item per line.
///
/// * array: each element;
/// * object: each member, as `mode` says;
/// * anything else (a scalar): checked and skipped.
///
/// Items before a syntax error have already been written when it is reported.
pub fn splat<R: Read, W: Write>(input: R, output: &mut W, mode: ObjectMode) -> Result<()> {
    let mut s = Scanner::new(input);
    let mut item = Vec::new();
    loop {
        s.skip_ws()?;
        match s.peek()? {
            None => return Ok(()),
            Some(b'[') => {
                s.pos += 1;
                s.skip_ws()?;
                if s.peek()? == Some(b']') {
                    s.pos += 1;
                    continue;
                }
                loop {
                    item.clear();
                    s.value(&mut item)?;
                    item.push(b'\n');
                    output.write_all(&item)?;
                    s.skip_ws()?;
                    match s.next()? {
                        b',' => continue,
                        b']' => break,
                        c => {
                            s.pos -= 1;
                            return s.err(format!("expected ',' or ']', found {}", show(c)));
                        }
                    }
                }
            }
            Some(b'{') => {
                s.pos += 1;
                s.skip_ws()?;
                if s.peek()? == Some(b'}') {
                    s.pos += 1;
                    continue;
                }
                loop {
                    item.clear();
                    if mode == ObjectMode::Singleton {
                        item.push(b'{');
                    }
                    s.skip_ws()?;
                    s.expect(b'"')?;
                    s.string(&mut item)?;
                    s.skip_ws()?;
                    s.expect(b':')?;
                    item.push(if mode == ObjectMode::Singleton { b':' } else { b'\n' });
                    s.value(&mut item)?;
                    if mode == ObjectMode::Singleton {
                        item.push(b'}');
                    }
                    item.push(b'\n');
                    output.write_all(&item)?;
                    s.skip_ws()?;
                    match s.next()? {
                        b',' => continue,
                        b'}' => break,
                        c => {
                            s.pos -= 1;
                            return s.err(format!("expected ',' or '}}', found {}", show(c)));
                        }
                    }
                }
            }
            Some(_) => {
                // A top-level scalar: check it, write nothing.
                item.clear();
                s.value(&mut item)?;
            }
        }
    }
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
        let s = "[{\"k\" : \"v\\\"w\"}, -12.5e-3, [true,false,null]]";
        let mut out = Vec::new();
        splat(OneByte(s.as_bytes()), &mut out, ObjectMode::Singleton).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "{\"k\":\"v\\\"w\"}\n-12.5e-3\n[true,false,null]\n");
    }
}
