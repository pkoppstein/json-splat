//! splat: stream the top-level items of JSON arrays and objects, one per line.
// (C) Copyright 2026 Peter Koppstein
// pkoppstein@gmail.com with claude.ai

use json_splat::{check_pointers, splat_at, Error, ObjectMode, Pointer};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage(me: &str) -> String {
    format!(
        "Usage: {me} [OPTIONS] [FILE]
       {me} [OPTIONS] POINTER FILE ...
       {me} [OPTIONS] -p POINTER [-p POINTER ...] [FILE ...]

Write the top-level items of each JSON value in each FILE (default, or '-':
standard input) as JSON Lines, one item per line:

  array    each element
  object   each member, as {{\"key\":value}} (default) or, with -k, as two lines
  scalar   skipped

A JSON Pointer (RFC 6901) such as /features selects what to splat instead of
the top level. With one argument, it is a FILE; with two or more, the first is
the POINTER ('' for the top level). With -p, every argument is a FILE, and -p
may be repeated. In a pointer, '-' selects every element of an array. A pointer
that selects nothing, or selects a scalar, produces nothing.

Items are copied as written, apart from whitespace between tokens, so numbers,
escapes and duplicate keys are kept. Several JSON values in a row are splatted
in turn. On a syntax error, items already written stay written.

Options:
  -p, --pointer POINTER  splat the values POINTER selects; may be repeated
  -k, --kv               write each object member as two lines: the key, then the value
  -h, --help             show this help
  -V, --version          show the version
"
    )
}

fn main() -> ExitCode {
    let mut args = std::env::args();
    let me = args
        .next()
        .as_deref()
        .map(|p| Path::new(p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "splat".into());
    let usage_error = |msg: String| {
        eprintln!("{me}: {msg}\nTry '{me} --help' for more information.");
        ExitCode::from(2)
    };

    let mut mode = ObjectMode::Singleton;
    let mut positional = Vec::new();
    let mut pointer_texts: Vec<String> = Vec::new();
    let mut only_positional = false;
    while let Some(a) = args.next() {
        if only_positional || a == "-" || !a.starts_with('-') {
            positional.push(a);
            continue;
        }
        if let Some(v) = a.strip_prefix("--pointer=") {
            pointer_texts.push(v.to_string());
            continue;
        }
        match a.as_str() {
            "--" => only_positional = true,
            "-p" | "--pointer" => match args.next() {
                Some(v) => pointer_texts.push(v),
                None => return usage_error(format!("option {a} needs a POINTER")),
            },
            "-k" | "--kv" => mode = ObjectMode::KeyValue,
            "-h" | "--help" => {
                print!("{}", usage(&me));
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("{me} {VERSION}");
                return ExitCode::SUCCESS;
            }
            _ => return usage_error(format!("unknown option {a}")),
        }
    }

    // Without -p, the first of two or more arguments is the pointer.
    let positional_pointer = pointer_texts.is_empty() && positional.len() >= 2;
    let files = if positional_pointer {
        pointer_texts.push(positional.remove(0));
        positional
    } else {
        positional
    };
    let files = if files.is_empty() { vec!["-".to_string()] } else { files };

    let mut pointers = Vec::new();
    for t in &pointer_texts {
        match Pointer::parse(t) {
            Ok(p) => pointers.push(p),
            Err(msg) if positional_pointer => {
                return usage_error(format!(
                    "{msg}\n(with two or more arguments, the first is the POINTER; \
                     to splat several whole files, use: {me} '' FILE ...)"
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
    let mut out = BufWriter::with_capacity(1 << 16, stdout.lock());
    for f in &files {
        let result = if f == "-" {
            splat_at(io::stdin().lock(), &mut out, mode, &pointers)
        } else {
            match File::open(f) {
                Ok(file) => splat_at(file, &mut out, mode, &pointers),
                Err(e) => Err(Error::Io(e)),
            }
        };
        if let Err(e) = result.and_then(|()| out.flush().map_err(Error::Io)) {
            if let Error::Io(ref io) = e {
                if io.kind() == io::ErrorKind::BrokenPipe {
                    return ExitCode::SUCCESS; // e.g. `splat big.json | head`
                }
            }
            let _ = out.flush();
            let name = if f == "-" { "<stdin>" } else { f.as_str() };
            eprintln!("{me}: {name}: {e}");
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}
