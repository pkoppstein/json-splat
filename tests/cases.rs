//! Runs the cases in tests/splat.test (format described at the top of that file).

use std::io::Write;
use std::process::{Command, Stdio};

struct Case {
    line: usize,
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
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'u' => {
                            let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                            let cp = u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape")?;
                            s.push(char::from_u32(cp).ok_or("bad \\u escape")?);
                        }
                        c => s.push(c), // '"', '\\', '/'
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

fn parse_cases(text: &str) -> Vec<Case> {
    let lines: Vec<&str> = text.lines().collect();
    let mut cases = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() || l.starts_with('#') {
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
        let args = parse_args(lines.get(i).copied().unwrap_or(""))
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
        cases.push(Case { line: start, fail, args, input, output });
    }
    cases
}

#[test]
fn splat_test_cases() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/splat.test");
    let text = std::fs::read_to_string(path).expect("read tests/splat.test");
    let cases = parse_cases(&text);
    assert!(!cases.is_empty(), "no cases found in {path}");

    let mut failures = Vec::new();
    for c in &cases {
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
        if got != c.output {
            problems.push(format!("stdout: expected {:?}, got {:?}", c.output, got));
        }
        match &c.fail {
            None if status != 0 => problems.push(format!("exit status {status}; stderr: {stderr}")),
            Some((want, _)) if status != *want => {
                problems.push(format!("exit status: expected {want}, got {status}; stderr: {stderr}"))
            }
            Some((_, msg)) if !stderr.contains(msg.as_str()) => {
                problems.push(format!("stderr does not contain {msg:?}: {stderr}"))
            }
            _ => {}
        }
        if !problems.is_empty() {
            failures.push(format!("splat.test:{}: splat {:?}\n  {}", c.line, c.args, problems.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
    eprintln!("{} cases passed", cases.len());
}
