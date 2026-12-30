//! Checks the invariants listed in CORRECTNESS.md on generated documents.
//! The generator is seeded, so every run tests the same documents.

use json_splat::{check_pointers, splat, splat_at, ObjectMode, Options, Pointer};
use std::io;

const DOCUMENTS: u64 = 5_000;

enum Value {
    Scalar(&'static str),
    Array(Vec<Value>),
    Object(Vec<(&'static str, Value)>),
}
use Value::*;

/// Scalars and keys, as JSON text, chosen to be awkward.
const SCALARS: &[&str] = &[
    "0", "-0.0", "1.50e+10", "1E-7", "100000000000000000000000000001", "true", "false", "null",
    r#""""#, r#""  ""#, r#""a\u00e9\n\"\\""#, r#"", ] } : [ {""#, "\"é\u{2028}\u{85}\u{1F600}\"", r#""\ud800""#,
];
const KEYS: &[&str] = &[r#""a""#, r#""b""#, r#""a""#, r#""\u0061""#, r#""""#, r#""0""#, r#""-""#, r#""x\ny""#, "\"é\""];

/// A small pseudo-random number generator (SplitMix64).
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
    fn value(&mut self, depth: usize) -> Value {
        match self.below(if depth > 4 { 1 } else { 3 }) {
            0 => Scalar(SCALARS[self.below(SCALARS.len())]),
            1 => self.array(depth),
            _ => self.object(depth),
        }
    }
    fn array(&mut self, depth: usize) -> Value {
        Array((0..self.below(5)).map(|_| self.value(depth + 1)).collect())
    }
    fn object(&mut self, depth: usize) -> Value {
        Object((0..self.below(5)).map(|_| (KEYS[self.below(KEYS.len())], self.value(depth + 1))).collect())
    }
}

/// Write `v` as JSON text, calling `ws` wherever whitespace is allowed.
fn write(v: &Value, out: &mut String, ws: &mut dyn FnMut(&mut String)) {
    let (open, close, n) = match v {
        Scalar(s) => return out.push_str(s),
        Array(a) => ('[', ']', a.len()),
        Object(o) => ('{', '}', o.len()),
    };
    out.push(open);
    ws(out);
    for i in 0..n {
        if i > 0 {
            out.push(',');
            ws(out);
        }
        match v {
            Object(o) => {
                out.push_str(o[i].0);
                ws(out);
                out.push(':');
                ws(out);
                write(&o[i].1, out, ws);
            }
            Array(a) => write(&a[i], out, ws),
            Scalar(_) => unreachable!(),
        }
        ws(out);
    }
    out.push(close);
}

fn compact(v: &Value) -> String {
    let mut s = String::new();
    write(v, &mut s, &mut |_| {});
    s
}

fn spaced(v: &Value, rng: &mut Rng) -> String {
    let mut s = String::new();
    write(v, &mut s, &mut |o| o.push_str(["", " ", "\n\t", "\r\n  "][rng.below(4)]));
    s
}

fn lines(text: &str, mode: ObjectMode) -> Vec<String> {
    let mut out = Vec::new();
    splat(text.as_bytes(), &mut out, mode).unwrap_or_else(|e| panic!("{e}: {text}"));
    let out = String::from_utf8(out).unwrap();
    assert!(out.is_empty() || out.ends_with('\n'));
    out.split_terminator('\n').map(str::to_string).collect()
}

/// Each line is exactly the item it should be, which covers count, order, losslessness and
/// validity; and the lines together reconstruct the source. Reconstruction alone would not
/// be enough: `[],[null` and `""]` reconstruct `[[],[null,""]]`, but neither is valid.
#[test]
fn lines_are_the_items_and_reconstruct_the_source() {
    let mut rng = Rng(1);
    for _ in 0..DOCUMENTS {
        let v = rng.array(0);
        let Array(items) = &v else { unreachable!() };
        let text = spaced(&v, &mut rng);
        let expected: Vec<String> = items.iter().map(compact).collect();
        let got = lines(&text, ObjectMode::Singleton);
        assert_eq!(got, expected);
        assert_eq!(format!("[{}]", got.join(",")), compact(&v));
        assert_eq!(lines(&text, ObjectMode::KeyValue), expected);
        assert!(lines(&text, ObjectMode::Keys).is_empty());

        let v = rng.object(0);
        let Object(members) = &v else { unreachable!() };
        let text = spaced(&v, &mut rng);
        let expected: Vec<String> = members.iter().map(|(k, x)| format!("{{{k}:{}}}", compact(x))).collect();
        let got = lines(&text, ObjectMode::Singleton);
        assert_eq!(got, expected);
        let inner: Vec<&str> = got.iter().map(|l| &l[1..l.len() - 1]).collect();
        assert_eq!(format!("{{{}}}", inner.join(",")), compact(&v));

        let expected: Vec<String> = members.iter().flat_map(|(k, x)| [k.to_string(), compact(x)]).collect();
        let got = lines(&text, ObjectMode::KeyValue);
        assert_eq!(got, expected);
        let pairs: Vec<String> = got.chunks(2).map(|kv| format!("{}:{}", kv[0], kv[1])).collect();
        assert_eq!(format!("{{{}}}", pairs.join(",")), compact(&v));

        let keys: Vec<&str> = members.iter().map(|(k, _)| *k).collect();
        assert_eq!(lines(&text, ObjectMode::Keys), keys);
    }
}

/// Whitespace between tokens never affects the output.
#[test]
fn layout_does_not_matter() {
    let mut rng = Rng(2);
    for _ in 0..DOCUMENTS {
        let v = rng.value(0);
        for mode in [ObjectMode::Singleton, ObjectMode::KeyValue] {
            assert_eq!(lines(&spaced(&v, &mut rng), mode), lines(&compact(&v), mode));
        }
    }
}

/// Splatting at a pointer gives what splatting the selected value by itself gives.
#[test]
fn pointer_output_is_the_selected_values_output() {
    let mut rng = Rng(3);
    for _ in 0..DOCUMENTS {
        let (v, w) = (rng.value(1), rng.value(1));
        let (pv, pw) = (spaced(&v, &mut rng), spaced(&w, &mut rng));
        let mut expected = lines(&pv, ObjectMode::Singleton);
        for (doc, pointers) in [
            (format!("{{\"x\":{pw},\"y\":[{pw}, {pv}]}}"), vec!["/y/1"]),
            (format!("{{\"x\":{pw},\"y\":[{pw}, {pv}]}}"), vec![".y[1]"]),
            (format!("[[{pw}],{{\"k\":{pv}}}]"), vec!["/-/k"]),
            (format!("[[{pw}],{{\"k\":{pv}}}]"), vec![".[].k"]),
        ] {
            let ps: Vec<Pointer> = pointers.iter().map(|p| Pointer::parse(p).unwrap()).collect();
            let mut out = Vec::new();
            splat_at(doc.as_bytes(), &mut out, ObjectMode::Singleton, &ps).unwrap();
            let got = String::from_utf8(out).unwrap();
            assert_eq!(got.split_terminator('\n').collect::<Vec<_>>(), expected, "{doc}");
        }
        // two pointers: document order, whatever order they are given in
        expected.extend(lines(&pw, ObjectMode::Singleton));
        let doc = format!("{{\"p\":{pv},\"q\":{pw}}}");
        let ps = [Pointer::parse("/q").unwrap(), Pointer::parse("/p").unwrap()];
        let mut out = Vec::new();
        splat_at(doc.as_bytes(), &mut out, ObjectMode::Singleton, &ps).unwrap();
        assert_eq!(String::from_utf8(out).unwrap().split_terminator('\n').collect::<Vec<_>>(), expected);
    }
}

/// If the input is cut short anywhere, the output is a beginning of the full output,
/// ending with a whole line.
#[test]
fn truncated_input_gives_a_beginning_of_the_output() {
    let mut rng = Rng(4);
    for _ in 0..DOCUMENTS / 10 {
        let (a, o) = (rng.array(0), rng.object(0));
        let doc = format!("{} {}", spaced(&a, &mut rng), spaced(&o, &mut rng));
        let mut full = Vec::new();
        splat(doc.as_bytes(), &mut full, ObjectMode::Singleton).unwrap();
        for cut in 0..doc.len() {
            let mut out = Vec::new();
            let _ = splat(&doc.as_bytes()[..cut], &mut out, ObjectMode::Singleton);
            assert!(full.starts_with(&out) && (out.is_empty() || out.ends_with(b"\n")), "{doc:?} cut at {cut}");
        }
    }
}

/// With `scalars`, a scalar gives one line, itself; arrays and objects are not affected.
#[test]
fn scalars() {
    let mut rng = Rng(5);
    let ps = [Pointer::parse("/-/k").unwrap()];
    for _ in 0..DOCUMENTS {
        let values: Vec<Value> = (0..4).map(|_| rng.value(0)).collect();
        for mode in [ObjectMode::Singleton, ObjectMode::KeyValue] {
            let options = Options { mode, scalars: true };
            let mut expected = String::new();
            for v in &values {
                match v {
                    Scalar(s) => expected.push_str(&format!("{s}\n")),
                    _ => lines(&compact(v), mode).iter().for_each(|l| expected.push_str(&format!("{l}\n"))),
                }
            }
            let texts: Vec<String> = values.iter().map(|v| spaced(v, &mut rng)).collect();
            let mut out = Vec::new();
            splat(texts.join("\n").as_bytes(), &mut out, options).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), expected);

            // the same values, selected by a pointer
            let members: Vec<String> = texts.iter().map(|t| format!("{{\"x\":0, \"k\": {t}}}")).collect();
            let doc = format!("[{}]", members.join(" , "));
            let mut out = Vec::new();
            splat_at(doc.as_bytes(), &mut out, options, &ps).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), expected);

            // cut short, it gives whole lines from the beginning of the same output
            let mut cut = rng.below(doc.len());
            while !doc.is_char_boundary(cut) {
                cut -= 1;
            }
            let mut out = Vec::new();
            let _ = splat_at(&doc.as_bytes()[..cut], &mut out, options, &ps);
            assert!(out.is_empty() || out.ends_with(b"\n"));
            assert!(expected.as_bytes().starts_with(&out));
        }
    }
}

/// Delivers `data` a few bytes at a time, with interruptions, as a pipe or terminal might.
struct Pieces<'a> {
    data: &'a [u8],
    rng: Rng,
}
impl io::Read for Pieces<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.rng.below(4) == 0 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = (1 + self.rng.below(3)).min(self.data.len()).min(buf.len());
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

fn splat_lines(doc: &str, mode: ObjectMode, pointer: &str) -> Vec<String> {
    let mut options = Options::from(mode);
    options.scalars = true;
    let mut out = Vec::new();
    splat_at(doc.as_bytes(), &mut out, options, &[Pointer::parse(pointer).unwrap()]).unwrap();
    String::from_utf8(out).unwrap().split_terminator('\n').map(str::to_string).collect()
}

/// With `Paths` or `ArrayPaths`, each element, member or scalar comes with its path, and the
/// keys and the values are exactly as in the source.
#[test]
fn paths() {
    let mut rng = Rng(7);
    for _ in 0..DOCUMENTS {
        let values: Vec<Value> = (0..4).map(|_| rng.value(0)).collect();
        let members: Vec<String> =
            values.iter().map(|v| format!("{{\"x\":[0], \"k\\u0041\" : {}}}", spaced(v, &mut rng))).collect();
        let doc = format!("[{}]", members.join(" , "));
        let (mut dot, mut array) = (Vec::new(), Vec::new());
        for (n, v) in values.iter().enumerate() {
            let (d, a) = (format!(".[{n}].\"k\\u0041\""), format!("[{n},\"k\\u0041\""));
            match v {
                Scalar(s) => {
                    dot.push(format!("{d}\t{s}"));
                    array.push(format!("{a}]\t{s}"));
                }
                Array(items) => {
                    for (i, x) in items.iter().enumerate() {
                        dot.push(format!("{d}[{i}]\t{}", compact(x)));
                        array.push(format!("{a},{i}]\t{}", compact(x)));
                    }
                }
                Object(members) => {
                    for (k, x) in members {
                        let name = if matches!(*k, "\"a\"" | "\"b\"") { k.trim_matches('"') } else { k };
                        dot.push(format!("{d}.{name}\t{}", compact(x)));
                        array.push(format!("{a},{k}]\t{}", compact(x)));
                    }
                }
            }
        }
        assert_eq!(splat_lines(&doc, ObjectMode::Paths, ".[].kA"), dot, "{doc}");
        assert_eq!(splat_lines(&doc, ObjectMode::ArrayPaths, "/-/kA"), array, "{doc}");
    }
}

/// Each path that `Paths` writes selects the value that it was written with.
#[test]
fn paths_lead_back() {
    let mut rng = Rng(8);
    for _ in 0..DOCUMENTS {
        let v = rng.value(0);
        let doc = spaced(&v, &mut rng);
        let found = splat_lines(&doc, ObjectMode::Paths, ".");
        for line in &found {
            let (path, value) = line.split_once('\t').unwrap();
            assert!(!value.contains('\t'), "{line}");
            // If a key is repeated, its path selects the values of all occurrences.
            let same = Pointer::parse(path).unwrap();
            let expected: Vec<String> = found
                .iter()
                .map(|l| l.split_once('\t').unwrap())
                .filter(|(p, _)| {
                    let p = Pointer::parse(p).unwrap();
                    check_pointers(&[same.clone(), p]).is_ok_and(|kept| kept.len() == 1)
                })
                .flat_map(|(_, v)| splat_lines(v, ObjectMode::Singleton, "."))
                .collect();
            assert_eq!(splat_lines(&doc, ObjectMode::Singleton, path), expected, "{path} in {doc}");
        }
    }
}

/// The entries are the lines that `-k` writes, two by two, or the elements with their indices.
#[test]
fn entries() {
    let mut rng = Rng(10);
    for _ in 0..DOCUMENTS {
        let v = rng.value(0);
        let doc = spaced(&v, &mut rng);
        let parts = lines(&doc, ObjectMode::KeyValue);
        let pairs: Vec<(String, String)> = match &v {
            Array(_) => parts.into_iter().enumerate().map(|(i, value)| (i.to_string(), value)).collect(),
            _ => parts.chunks(2).map(|pair| (pair[0].clone(), pair[1].clone())).collect(),
        };
        let expected: Vec<String> =
            pairs.iter().map(|(key, value)| format!("{{\"key\":{key},\"value\":{value}}}")).collect();
        assert_eq!(lines(&doc, ObjectMode::Entries), expected, "{doc}");
    }
}

/// Read CSV: a quoted field gives its text, and any other field is as it stands.
fn read_csv(text: &str) -> Vec<Vec<(bool, String)>> {
    let (mut rows, mut row, mut chars) = (Vec::new(), Vec::new(), text.chars().peekable());
    while chars.peek().is_some() {
        let (mut field, quoted) = (String::new(), chars.next_if_eq(&'"').is_some());
        if quoted {
            loop {
                match chars.next().expect("an unclosed quotation mark") {
                    '"' if chars.next_if_eq(&'"').is_none() => break,
                    c => field.push(c),
                }
            }
        }
        while let Some(c) = chars.next_if(|c| !matches!(c, ',' | '\n')) {
            assert!(!quoted, "text after a quoted field");
            field.push(c);
        }
        row.push((quoted, field));
        if chars.next().expect("no line break at the end") == '\n' {
            rows.push(std::mem::take(&mut row));
        }
    }
    rows
}

/// Read TSV: `None` is null, and any other field is its text.
fn read_tsv(text: &str) -> Vec<Vec<Option<String>>> {
    let field = |field: &str| {
        let (mut out, mut chars) = (String::new(), field.chars());
        while let Some(c) = chars.next() {
            out.push(match c {
                '\\' => match chars.next().expect("a backslash at the end of a field") {
                    't' => '\t',
                    'n' => '\n',
                    'r' => '\r',
                    '\\' => '\\',
                    other => panic!("\\{other} in {field:?}"),
                },
                c => c,
            });
        }
        out
    };
    let rows = text.strip_suffix('\n').map_or(Vec::new(), |t| t.split('\n').collect());
    rows.iter().map(|row| row.split('\t').map(|f| (f != "\\N").then(|| field(f))).collect()).collect()
}

/// CSV and TSV, when read back, give every string and number, and the JSON text of nested values.
#[test]
fn csv_and_tsv() {
    let decoded = [
        "", "  ", "a\u{e9}\n\"\\", ", ] } : [ {", "\u{e9}\u{2028}\u{85}\u{1F600}", "\u{FFFD}",
    ];
    let mut rng = Rng(9);
    for _ in 0..DOCUMENTS {
        let rows: Vec<Vec<Value>> =
            (0..rng.below(4)).map(|_| (0..1 + rng.below(5)).map(|_| rng.value(0)).collect()).collect();
        let expected: Vec<Vec<(bool, String)>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|v| match v {
                        Scalar("null") => (false, String::new()),
                        Scalar(s) if s.starts_with('"') => {
                            let strings = SCALARS.iter().filter(|s| s.starts_with('"'));
                            let n = strings.clone().position(|x| x == s).unwrap();
                            (true, decoded[n].to_string())
                        }
                        Scalar(s) => (false, s.to_string()),
                        nested => (true, compact(nested)),
                    })
                    .collect()
            })
            .collect();
        let doc = spaced(&Array(rows.into_iter().map(Array).collect()), &mut rng);
        let mut out = Vec::new();
        splat(doc.as_bytes(), &mut out, ObjectMode::Csv).unwrap();
        assert_eq!(read_csv(&String::from_utf8(out).unwrap()), expected, "{doc}");

        let expected: Vec<Vec<Option<String>>> = expected
            .into_iter()
            .map(|row| row.into_iter().map(|(quoted, f)| (quoted || !f.is_empty()).then_some(f)).collect())
            .collect();
        let mut out = Vec::new();
        splat(doc.as_bytes(), &mut out, ObjectMode::Tsv).unwrap();
        assert_eq!(read_tsv(&String::from_utf8(out).unwrap()), expected, "{doc}");
    }
}

/// Like a terminal at which ^D is typed after `text`: it can be read again after the end.
struct Terminal<'a> {
    text: &'a [u8],
    ends: usize,
}
impl io::Read for Terminal<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.text.is_empty() {
            self.ends += 1;
            assert_eq!(self.ends, 1, "read again after the end");
        }
        let n = self.text.len().min(buf.len());
        buf[..n].copy_from_slice(&self.text[..n]);
        self.text = &self.text[n..];
        Ok(n)
    }
}

/// The end of the input is final, whether or not it comes at a suitable place.
#[test]
fn nothing_is_read_after_the_end() {
    let doc = "[1, {\"a\": [true, \"x\"]}] {\"b\": 2} 34\n";
    for cut in 0..=doc.len() {
        for pointer in [".", ".[1].a", ".b"] {
            let input = Terminal { text: &doc.as_bytes()[..cut], ends: 0 };
            let _ = splat_at(input, &mut Vec::new(), ObjectMode::Singleton, &[Pointer::parse(pointer).unwrap()]);
        }
    }
}

/// It makes no difference how the input is delivered.
#[test]
fn delivery_does_not_matter() {
    let mut rng = Rng(6);
    for seed in 0..DOCUMENTS {
        let v = rng.value(0);
        let text = spaced(&v, &mut rng);
        let mut out = Vec::new();
        splat(Pieces { data: text.as_bytes(), rng: Rng(seed) }, &mut out, ObjectMode::Singleton).unwrap();
        let got: Vec<String> =
            String::from_utf8(out).unwrap().split_terminator('\n').map(str::to_string).collect();
        assert_eq!(got, lines(&text, ObjectMode::Singleton), "{text}");
    }
}

/// It makes no difference where the end of splat's input buffer (64 KiB) falls.
#[test]
fn buffer_boundaries_do_not_matter() {
    let item = r#"{ "a\u00e9\n" : [ -1.50e+10 , true , "x  y" ] }"#;
    let expected = r#"{"a\u00e9\n":[-1.50e+10,true,"x  y"]}"#;
    let count = 3 * 65_536 / item.len();
    let items = vec![item; count].join(",");
    for shift in 0..=item.len() {
        let got = lines(&format!("{}[{items}]", " ".repeat(shift)), ObjectMode::Singleton);
        assert_eq!(got, vec![expected; count], "shifted by {shift}");
    }
    let long = format!("\"{}\"", "x".repeat(200_000));
    assert_eq!(lines(&format!("[{long}, {long}]"), ObjectMode::Singleton), [&*long, &*long]);
}
