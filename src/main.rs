//! splat: stream the top-level items of JSON arrays and objects, one per line.
// (C) Copyright 2026 Peter Koppstein
// pkoppstein@gmail.com with claude.ai

use json_splat::{splat, Error, ObjectMode};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage(me: &str) -> String {
    format!(
        "Usage: {me} [OPTIONS] [FILE ...]

Write the top-level items of each JSON value in FILE (default: standard input)
as JSON Lines, one item per line:

  array    each element
  object   each member, as {{\"key\":value}} (default) or, with -k, as two lines
  scalar   skipped

Items are copied as written, apart from whitespace between tokens, so numbers,
escapes and duplicate keys are kept. Several JSON values in a row are splatted
in turn. On a syntax error, items already written stay written.

Options:
  -k, --kv       write each object member as two lines: the key, then the value
  -h, --help     show this help
  -V, --version  show the version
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

    let mut mode = ObjectMode::Singleton;
    let mut files = Vec::new();
    let mut only_files = false;
    for a in args {
        if only_files || a == "-" || !a.starts_with('-') {
            files.push(a);
            continue;
        }
        match a.as_str() {
            "--" => only_files = true,
            "-k" | "--kv" => mode = ObjectMode::KeyValue,
            "-h" | "--help" => {
                print!("{}", usage(&me));
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("{me} {VERSION}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("{me}: unknown option {a}\n\n{}", usage(&me));
                return ExitCode::from(2);
            }
        }
    }
    if files.is_empty() {
        files.push("-".into());
    }

    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(1 << 16, stdout.lock());
    for f in &files {
        let result = if f == "-" {
            splat(io::stdin().lock(), &mut out, mode)
        } else {
            match File::open(f) {
                Ok(file) => splat(file, &mut out, mode),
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
