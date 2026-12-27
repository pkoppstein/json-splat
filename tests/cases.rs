//! Runs the cases in tests/splat.test (format described at the top of that file).
//!
//!   cargo test --release --test cases                    a short summary
//!   cargo test --release --test cases -- --verbose       (or -v) also a line for each case
//!   cargo test --release --test cases -- -v surrogate    only cases whose heading, arguments
//!                                                        or input contain "surrogate"
//!   cargo test --release --test cases -- -v 142          only the case at line 142
//!
//! This file has its own main function (Cargo.toml: harness = false), so that it can
//! have its own options and report the number of cases.

use std::io::Write;
use std::process::{Command, ExitCode, Stdio};

struct Case {
    /// The heading it is under: the last comment of the form `# ---- heading ----`.
    heading: String,
    /// The first and last lines of the case in the file.
    line: usize,
    last_line: usize,
    args_text: String,
    fail: Option<(i32, String)>,
    args: Vec<String>,
    input: String,
    output: Vec<String>,
}

/// Parse a JSON array of strings, e.g. `["-p", "/a~1b", ""]`.
fn parse_args(text: &str) -> Result<Vec<String>, String> {
    let mut chars = text.trim().chars().peekable();
    let skip_ws = |c: &mut std::iter::Peekable<std::str::Chars>| {
        while c.peek().is_some_and(|c| c.is_whitespace()) {
            c.next();
        }
    };
    if chars.next() != Some('[') {
        return Err("expected '['".into());
    }
    let mut out = Vec::new();
    skip_ws(&mut chars);
    if chars.peek() == Some(&']') {
        chars.next();
    } else {
        loop {
            skip_ws(&mut chars);
            if chars.next() != Some('"') {
                return Err("expected a string".into());
            }
            let mut s = String::new();
            loop {
                match chars.next().ok_or("unterminated string")? {
                    '"' => break,
                    '\\' => match chars.next().ok_or("unterminated escape")? {
                        c @ ('"' | '\\' | '/') => s.push(c),
                        'b' => s.push('\u{8}'),
                        'f' => s.push('\u{c}'),
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        'u' => {
                            let mut cp = hex4(&mut chars)?;
                            if (0xD800..0xDC00).contains(&cp) {
                                // the first half of a surrogate pair
                                if (chars.next(), chars.next()) != (Some('\\'), Some('u')) {
                                    return Err("unpaired surrogate".into());
                                }
                                let low = hex4(&mut chars)?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return Err("unpaired surrogate".into());
                                }
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                            }
                            s.push(char::from_u32(cp).ok_or("unpaired surrogate")?);
                        }
                        c => return Err(format!("unknown escape \\{c}")),
                    },
                    c => s.push(c),
                }
            }
            out.push(s);
            skip_ws(&mut chars);
            match chars.next() {
                Some(',') => continue,
                Some(']') => break,
                _ => return Err("expected ',' or ']'".into()),
            }
        }
    }
    skip_ws(&mut chars);
    if chars.next().is_some() {
        return Err("text after ']'".into());
    }
    Ok(out)
}

/// The value of the four hexadecimal digits after `\u`.
fn hex4(chars: &mut impl Iterator<Item = char>) -> Result<u32, String> {
    (0..4).try_fold(0, |n, _| {
        let digit = chars.next().and_then(|c| c.to_digit(16));
        Ok(n * 16 + digit.ok_or("\\u needs four hexadecimal digits")?)
    })
}

fn parse_cases(text: &str) -> Vec<Case> {
    let lines: Vec<&str> = text.lines().collect();
    let mut cases = Vec::new();
    let mut heading = String::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() || l.starts_with('#') {
            if let Some(h) = l.strip_prefix("# ----") {
                heading = h.trim_matches(|c| c == ' ' || c == '-').to_string();
            }
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut fail = None;
        if let Some(rest) = l.strip_prefix("%%FAIL") {
            let rest = rest.trim();
            let (status, msg) = rest.split_once(' ').unwrap_or((rest, ""));
            let status = status
                .parse()
                .unwrap_or_else(|_| panic!("splat.test:{start}: %%FAIL needs an exit status"));
            fail = Some((status, msg.trim().to_string()));
            i += 1;
        }
        let args_text = lines.get(i).copied().unwrap_or("").to_string();
        let args = parse_args(&args_text)
            .unwrap_or_else(|e| panic!("splat.test:{}: bad ARGS line: {e}", i + 1));
        let input = lines
            .get(i + 1)
            .unwrap_or_else(|| panic!("splat.test:{}: missing INPUT line", i + 2))
            .to_string();
        i += 2;
        let mut output = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            output.push(lines[i].to_string());
            i += 1;
        }
        let heading = heading.clone();
        cases.push(Case { heading, line: start, last_line: i, args_text, fail, args, input, output });
    }
    cases
}

/// Run one case; return a description of each thing that was wrong.
fn run(c: &Case) -> Vec<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_splat"))
        .args(&c.args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run splat");
    // splat may exit before reading its input (e.g. on a usage error)
    let _ = child.stdin.take().unwrap().write_all(format!("{}\n", c.input).as_bytes());
    let out = child.wait_with_output().expect("wait for splat");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let got: Vec<&str> = stdout.lines().collect();
    let status = out.status.code().unwrap_or(-1);

    let mut problems = Vec::new();
    let expected: String = c.output.iter().map(|line| format!("{line}\n")).collect();
    if got != c.output {
        problems.push(format!("expected output: {:?}\n       actual output:   {:?}", c.output, got));
    } else if out.stdout != expected.as_bytes() {
        // the same lines, but not the same bytes: e.g. the final newline is missing
        problems.push(format!("expected output: {expected:?}\n       actual output:   {stdout:?}"));
    }
    let (want, text) = c.fail.as_ref().map_or((0, ""), |(status, text)| (*status, text.as_str()));
    if status != want {
        problems.push(format!("expected exit status {want}, got {status}; stderr: {}", stderr.trim_end()));
    } else if !stderr.contains(text) {
        problems.push(format!("expected stderr to contain {text:?}; stderr: {}", stderr.trim_end()));
    }
    problems
}

fn main() -> ExitCode {
    let mut verbose = false;
    let mut filters: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-v" | "--verbose" => verbose = true,
            // `cargo test -- OPTIONS` gives the same options to every test program, so
            // accept, and otherwise ignore, those of Rust's standard one.
            "--list" => return ExitCode::SUCCESS,
            "--test-threads" | "--skip" | "--format" | "--color" | "--logfile" | "--shuffle-seed" | "-Z" => {
                args.next();
            }
            "-q" | "--quiet" | "--nocapture" | "--no-capture" | "--show-output" | "--exact" | "--ignored"
            | "--include-ignored" | "--test" | "--bench" | "--report-time" | "--ensure-time" | "--shuffle"
            | "--exclude-should-panic" | "--force-run-in-process" => {}
            _ if ["--test-threads=", "--skip=", "--format=", "--color=", "--logfile=", "--shuffle-seed="]
                .iter()
                .any(|o| a.starts_with(o)) => {}
            _ if a.starts_with('-') => {
                eprintln!("tests/cases.rs: unknown option: {a}");
                return ExitCode::from(2);
            }
            _ => filters.push(a),
        }
    }

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/splat.test");
    let text = std::fs::read_to_string(path).expect("read tests/splat.test");
    let all = parse_cases(&text);
    assert!(!all.is_empty(), "no cases found in {path}");
    let selected = |c: &Case| {
        filters.is_empty()
            || filters.iter().any(|f| match f.parse::<usize>() {
                Ok(n) => (c.line..=c.last_line).contains(&n),
                Err(_) => [&c.heading, &c.args_text, &c.input].iter().any(|t| t.contains(f.as_str())),
            })
    };
    let cases: Vec<&Case> = all.iter().filter(|c| selected(c)).collect();

    let mut failed = 0;
    let mut heading = "";
    for c in &cases {
        let problems = run(c);
        if verbose && c.heading != heading {
            println!("\n{}", c.heading);
            heading = &c.heading;
        }
        if verbose || !problems.is_empty() {
            let result = if problems.is_empty() { "ok    " } else { "FAILED" };
            let expected = c.fail.as_ref().map_or(String::new(), |(s, _)| format!("  (exit status {s})"));
            println!("{result} splat.test:{:<4} {}  {}{expected}", c.line, c.args_text, c.input);
        }
        for p in &problems {
            println!("       {p}");
        }
        failed += usize::from(!problems.is_empty());
    }

    let must_fail = cases.iter().filter(|c| c.fail.is_some()).count();
    println!("\nsplat.test: {} passed, {failed} failed", cases.len() - failed);
    println!("  cases run: {} of {}", cases.len(), all.len());
    println!("  splat should succeed: {}; splat should report an error: {must_fail}\n", cases.len() - must_fail);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
