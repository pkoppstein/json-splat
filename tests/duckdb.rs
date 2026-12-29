// (C) Copyright 2026 Peter Koppstein
// pkoppstein@gmail.com with claude.ai

//! Does DuckDB read the output of `splat --csv` correctly, with the command that README.md
//! recommends? This needs the `duckdb` command, so it runs only on request:
//!
//! cargo test --release --test duckdb -- --ignored --nocapture

use std::io::Write;
use std::process::{Command, Stdio};

const FILES: u64 = 300;

/// Pieces of strings, as in JSON and as the text they stand for.
const PIECES: [(&str, &str); 30] = [
    ("\\\"", "\""),
    ("\\\"\\\"", "\"\""),
    (",", ","),
    ("\\n", "\n"),
    ("\\r", "\r"),
    ("\\r\\n", "\r\n"),
    ("\\t", "\t"),
    ("\\\\", "\\"),
    ("\\\\\\\"", "\\\""),
    ("\\/", "/"),
    ("\\u0000", "\0"),
    ("\\u001a", "\u{1a}"),
    ("\\ufeff", "\u{feff}"),
    ("\\u00e9", "é"),
    ("é", "é"),
    ("\\ud83e\\udd16", "🤖"),
    ("🤖", "🤖"),
    ("'", "'"),
    (";", ";"),
    ("|", "|"),
    ("#", "#"),
    (" ", " "),
    ("null", "null"),
    ("NULL", "NULL"),
    ("0", "0"),
    ("-", "-"),
    ("2026-12-28", "2026-12-28"),
    ("{", "{"),
    ("[1,2]", "[1,2]"),
    ("a", "a"),
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }
    /// A string, with its quotation marks, and its text.
    fn string(&mut self) -> (String, String) {
        let (mut json, mut text) = (String::from("\""), String::new());
        for _ in 0..self.below(6) {
            let (j, t) = PIECES[self.below(PIECES.len())];
            json += j;
            text += t;
        }
        (json + "\"", text)
    }
}

/// What the query in `load` gives for a value: NULL, or the bytes of its text.
fn hex(text: Option<&str>) -> String {
    text.map_or("null".into(), |t| t.bytes().map(|b| format!("{b:02X}")).collect())
}

fn pipe(command: &mut Command, input: &[u8]) -> Vec<u8> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("run the command");
    let mut stdin = child.stdin.take().unwrap();
    let out = std::thread::scope(|scope| {
        scope.spawn(move || stdin.write_all(input).expect("write to the command"));
        child.wait_with_output().unwrap()
    });
    assert!(out.status.success(), "{command:?} failed");
    out.stdout
}

#[test]
#[ignore = "needs duckdb"]
fn duckdb_reads_csv() {
    let version = Command::new("duckdb").arg("--version").output().expect("run duckdb: is it installed?");
    println!("DuckDB {}", String::from_utf8_lossy(&version.stdout).trim());
    let columns: Vec<String> =
        (0..5).map(|i| format!("coalesce(hex(encode(column{i}::VARCHAR)), 'null') AS c{i}")).collect();
    // As far as the first semicolon, apart from the table, this is the command in README.md.
    let load = format!(
        "CREATE TABLE t AS \
         FROM read_csv('/dev/stdin', header=false, delim=',', new_line='\\n', \
                       allow_quoted_nulls=false); \
         COPY (SELECT {} FROM t ORDER BY column0::BIGINT) \
         TO '/dev/stdout' (FORMAT csv, HEADER false, DELIMITER ' ')",
        columns.join(", ")
    );
    let mut rng = Rng(1);
    for file in 0..FILES {
        let (mut json, mut expected) = (Vec::new(), String::new());
        for row in 0..[5, 200, 3000][file as usize % 3] {
            let mut values = vec![row.to_string()];
            let mut fields = vec![hex(Some(&row.to_string()))];
            for _ in 0..3 {
                let (string, text) = rng.string();
                let null = rng.below(10) == 0;
                values.push(if null { "null".into() } else { string });
                fields.push(hex(if null { None } else { Some(&text) }));
            }
            let nested = match rng.below(2) {
                0 => format!("{{{}:[{},null,1.50]}}", rng.string().0, rng.string().0),
                _ => format!("[{},{{}}]", rng.string().0),
            };
            fields.push(hex(Some(&nested)));
            values.push(nested);
            json.push(format!("[{}]", values.join(", ")));
            // DuckDB, writing CSV, puts an empty string in quotation marks.
            let fields: Vec<String> =
                fields.into_iter().map(|f| if f.is_empty() { "\"\"".into() } else { f }).collect();
            expected += &(fields.join(" ") + "\n");
        }
        let json = format!("[{}]", json.join(",\n"));
        let csv = pipe(Command::new(env!("CARGO_BIN_EXE_splat")).arg("--csv"), json.as_bytes());
        // If DuckDB takes its user for an AI, it reads standard input twice, and so finds nothing.
        let mut duckdb = Command::new("duckdb");
        duckdb.env_remove("AI_AGENT").env_remove("CLAUDECODE").args(["-c", &load]);
        let read = pipe(&mut duckdb, &csv);
        assert_eq!(String::from_utf8_lossy(&read), expected, "file {file}");
    }
    println!("{FILES} files were read back exactly");

    // Rows of different lengths are rejected, unless DuckDB is told to expect them.
    let csv = pipe(Command::new(env!("CARGO_BIN_EXE_splat")).arg("--csv"), b"[[1,2,\"a\\nb\"],[3],[4,5]]");
    for (option, accepted) in [("", false), (", null_padding=true, parallel=false", true)] {
        let query = format!(
            "SELECT column0 + column1 FROM read_csv('/dev/stdin', header=false, delim=',', new_line='\\n', \
             allow_quoted_nulls=false{option})"
        );
        let mut duckdb = Command::new("duckdb");
        duckdb.env_remove("AI_AGENT").env_remove("CLAUDECODE").args(["-c", &query]);
        let mut child = duckdb.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(&csv).unwrap();
        assert_eq!(child.wait().unwrap().success(), accepted, "{query}");
    }
}
