//! splat: stream the top-level items of JSON arrays and objects, one per line.
// (C) Copyright 2026 Peter Koppstein
// pkoppstein@gmail.com with claude.ai

use json_splat::{check_pointers, splat_at, Error, ObjectMode, Options, Pointer};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage(me: &str) -> String {
    format!(
        "Usage: {me} [OPTIONS] [FILE]
       {me} [OPTIONS] POINTER FILE...
       {me} [OPTIONS] -p POINTER [-p POINTER]... [FILE]...

The pointer specifications can be interspersed with the OPTIONS.

Write the top-level items of each JSON value in each FILE (default, or '-':
standard input) as JSON Lines, one item per line:

           default                         with -k          with --keys
  array    each element                    the same         nothing
  object   each member, as {{\"key\":value}}   key, then value  each key
  scalar   nothing                         the same         nothing

With --scalars, a scalar produces itself.

With --paths or --array-paths, each element, member or (with --scalars) scalar
produces its path, a tab, and its value. For example:

  --paths        .a[0].\"b c\"     5       a jq path, which can be used as a POINTER
  --array-paths  [\"a\",0,\"b c\"]   5       an array, for further processing with jq

A POINTER selects what to splat instead of the top level. It can be written as a
jq path or as a JSON Pointer (RFC 6901):

  jq path        .     .a     .\"b c\"     .a[0]     .a[].b
  JSON Pointer   ''    /a     /b c       /a/0      /a/-/b

[] and - select every element of an array, but not the members of an object.
Paths may need quotation marks to protect them from the shell: '.a[].b'.

With one argument, it is a FILE; with two or more, the first is the POINTER
('.' for the top level). With -p, every argument is a FILE, and -p may be
repeated. A pointer that selects nothing produces nothing.

Items are copied as written, apart from whitespace between tokens, so numbers,
escapes and duplicate keys are kept. Several JSON values in a row are splatted
in turn. On a syntax error, items already written stay written.

Pointers:
  -p, --pointer POINTER  splat the values POINTER selects

OPTIONS:
  -k, --kv               write each object member as two lines: the key, then the value
      --keys             write only the keys of objects; arrays and scalars produce
                         nothing. Cannot be used with --scalars
      --paths            write the path to each item, a tab, and its value
      --array-paths      the same, with the path as an array of keys and indices
      --scalars          write a scalar as itself instead of skipping it
  -h, --help             show this help
  -V, --version          show the version

Only one of -k, --keys, --paths and --array-paths can be used.
"
    )
}

/// A writer that remembers whether it failed, so that an output error is not
/// reported as a problem with the input file.
struct Output<W> {
    inner: W,
    failed: bool,
}

impl<W: Write> Write for Output<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let r = self.inner.write(buf);
        self.failed |= matches!(&r, Err(e) if e.kind() != io::ErrorKind::Interrupted);
        r
    }
    fn flush(&mut self) -> io::Result<()> {
        let r = self.inner.flush();
        self.failed |= r.is_err();
        r
    }
}

fn main() -> ExitCode {
    // Arguments need not be valid UTF-8: a file name may contain any bytes.
    let mut args = std::env::args_os();
    let me = args
        .next()
        .map(|p| Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
        .map(|f| f.strip_suffix(std::env::consts::EXE_SUFFIX).unwrap_or(&f).to_string()) // .exe on Windows
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "splat".into());
    let usage_error = |msg: String| {
        eprintln!("{me}: {msg}\nTry '{me} --help' for more information.");
        ExitCode::from(2)
    };

    let mut options = Options::from(ObjectMode::Singleton);
    let mut modes: Vec<(&str, ObjectMode)> = Vec::new();
    let mut positional: Vec<OsString> = Vec::new();
    let mut pointer_texts: Vec<OsString> = Vec::new();
    let mut only_positional = false;
    while let Some(a) = args.next() {
        let text = a.to_string_lossy();
        if only_positional || a == "-" || !text.starts_with('-') {
            positional.push(a);
            continue;
        }
        if a.to_str().is_none() {
            return usage_error(format!("option {text} is not valid UTF-8"));
        }
        if let Some(v) = text.strip_prefix("--pointer=") {
            pointer_texts.push(v.into());
            continue;
        }
        match text.as_ref() {
            "--" => only_positional = true,
            "-p" | "--pointer" => match args.next() {
                Some(v) => pointer_texts.push(v),
                None => return usage_error(format!("option {text} needs a POINTER")),
            },
            "-k" | "--kv" => modes.push(("-k", ObjectMode::KeyValue)),
            "--keys" => modes.push(("--keys", ObjectMode::Keys)),
            "--paths" => modes.push(("--paths", ObjectMode::Paths)),
            "--array-paths" => modes.push(("--array-paths", ObjectMode::ArrayPaths)),
            "--scalars" => options.scalars = true,
            "-h" | "--help" => {
                print!("{}", usage(&me));
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("{me} {VERSION}");
                return ExitCode::SUCCESS;
            }
            _ => return usage_error(format!("unknown option {text}")),
        }
    }

    modes.sort_by_key(|(name, _)| *name);
    modes.dedup();
    match modes[..] {
        [] => {}
        [("--keys", _)] if options.scalars => {
            return usage_error("--keys cannot be used with --scalars".into());
        }
        [(_, mode)] => options.mode = mode,
        [(a, _), (b, _), ..] => return usage_error(format!("{a} cannot be used with {b}")),
    }

    // Without -p, the first of two or more arguments is the pointer.
    let positional_pointer = pointer_texts.is_empty() && positional.len() >= 2;
    let files = if positional_pointer {
        pointer_texts.push(positional.remove(0));
        positional
    } else {
        positional
    };
    let files = if files.is_empty() { vec!["-".into()] } else { files };

    let mut pointers = Vec::new();
    for t in &pointer_texts {
        let parsed = match t.to_str() {
            Some(t) => Pointer::parse(t),
            None => Err(format!("{t:?} is not a JSON Pointer or a jq path: it is not valid UTF-8")),
        };
        match parsed {
            Ok(p) => pointers.push(p),
            Err(msg) if positional_pointer => {
                return usage_error(format!(
                    "{msg}\n(with two or more arguments, the first is the POINTER; \
                     to splat several whole files, use: {me} . FILE ...)"
                ))
            }
            Err(msg) => return usage_error(msg),
        }
    }
    if pointers.is_empty() {
        pointers.push(Pointer::root());
    }
    let pointers = match check_pointers(&pointers) {
        Ok(p) => p,
        Err(msg) => return usage_error(msg),
    };

    let stdout = io::stdout();
    let output = Output { inner: stdout.lock(), failed: false };
    let mut out = BufWriter::with_capacity(1 << 16, output);
    for f in &files {
        let result = if f == "-" {
            splat_at(io::stdin().lock(), &mut out, options, &pointers)
        } else {
            match File::open(f) {
                Ok(file) => splat_at(file, &mut out, options, &pointers),
                Err(e) => Err(Error::Io(e)),
            }
        };
        // Whether or not there was an error, write the items found so far.
        let flushed = out.flush();
        if out.get_ref().failed {
            let e = match (result, flushed) {
                (Err(Error::Io(e)), _) | (_, Err(e)) => e,
                _ => io::Error::other("unknown error"),
            };
            if e.kind() == io::ErrorKind::BrokenPipe {
                return ExitCode::SUCCESS; // e.g. `splat big.json | head`
            }
            eprintln!("{me}: error writing output: {e}");
            return ExitCode::from(1);
        }
        if let Err(e) = result {
            let name = if f == "-" { "<stdin>".into() } else { f.to_string_lossy() };
            eprintln!("{me}: {name}: {e}");
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}
