# splat

`splat` writes the top-level items of top-level JSON arrays and
objects as [JSON Lines](https://jsonlines.org/), one array item 
per line for arrays, and one or two lines per key-value pair for
objects, depending on whether the --kv option is specified.
The program is useful for JSON files too large to load comfortably:
memory use stays at about one item, however big the input.

```
$ echo '[1, {"a": [2, 3]}, "x"]' | splat
1
{"a":[2,3]}
"x"
```

In jq terms, `splat` does what `jq -c '.[]'` does for an array, but without reading
the whole document into memory; it is much faster than the usual streaming idiom
`jq -cn --stream 'fromstream(1|truncate_stream(inputs))'`.

## What it does

| Top-level value | Output |
|---|---|
| array | each element, one per line |
| object | each key-value pair as a single-key object per line, or as a pair of lines (the key and its value) if `-k` |
| scalar (string, number, `true`, `false`, `null`) | nothing: it is checked and skipped |

Examples:

```
$ echo '{"a": 1, "b": [2]}' | splat
{"a":1}
{"b":[2]}

$ echo '{"a": 1, "b": [2]}' | splat -k
"a"
1
"b"
[2]
```

* **Lossless.** Items are copied verbatim except that whitespace between tokens 
  is removed so that each item fits on one line. Numbers of any size or precision, string
  escapes such as `\u00e9`, and duplicate keys come through unchanged.
* **Several values.** If the input holds several JSON values in a row (for example JSON
  Lines, or concatenated JSON), each one is splatted in turn.
* **Validation.** The input is checked against the JSON grammar as it is read. On a
  syntax error, `splat` reports the byte offset and exits with status 1; items before the
  error have already been written.
* **Pipes.** `splat huge.json | head` stops quietly when `head` exits.

## Usage

```
splat [OPTIONS] [FILE ...]

  -k, --kv       write each object member as two lines: the key, then the value
  -h, --help     show help
  -V, --version  show the version
```

With no FILE, or with `-`, `splat` reads standard input.

## How it works

`splat` does not convert any part of its input into JSON values, not even the
items it writes. Instead, a byte scanner reads the input once, checks it against the
JSON grammar, and keeps track of nesting, so that it knows where each top-level item
begins and ends. The bytes of one item at a time are held in memory and then written out,
minus the whitespace between tokens. Nesting is
tracked with an explicit stack, so deeply nested input does not overflow the call stack.
The program has no dependencies outside Rust's standard library.

## Performance

On `jeopardy.json` (a well-known [^jeopardy] 55.6 MB file holding an array of 216,930 objects), on a 2-vCPU Linux VM, median of 3
runs, each piped to `wc -l`:

| Command | Elapsed | Peak memory |
|---|---|---|
| `splat jeopardy.json` | 0.12 s | 2.3 MB |
| `jq -c '.[]' jeopardy.json` (jq 1.8.2) | 1.4 s | 228 MB |
| `jq -cn --stream 'fromstream(1\|truncate_stream(inputs))' jeopardy.json` | 6.3 s | 2.2 MB |

Peak memory is that of the largest process in the pipeline.

## Installation

```
cargo install json-splat
```

Or from a clone of this repository:

```
cargo install --path . --locked
```

This installs the command `splat`. The package is named `json-splat` because `splat` is
already taken on crates.io.

## Limitations and plans

* Strings are not checked for valid UTF-8: invalid bytes are copied through unchanged.
* Only top-level items can be splatted. Selecting a nested array or object with a
  JSON Pointer (RFC 6901) such as `/features` is planned.

## See also

* [jm and jm.py](https://github.com/pkoppstein/jm), scripts with the same purpose, built on PHP's
  JSON Machine and Python's ijson respectively.
* jq's `--stream` option.

## License

MIT. Copyright (c) 2026 Peter Koppstein.

See the LICENSE file.

## Footnotes

[^jeopardy]: *Jeopardy!* clues scraped from the [J! Archive](https://j-archive.com/),
    [posted to Reddit's r/datasets](https://www.reddit.com/r/datasets/comments/1uyd0t/200000_jeopardy_questions_in_a_json_file/)
    by user trexmatt.
    Also available at https://www.kaggle.com/datasets/aravindram11/jeopardy-dataset-updated .
    Other download links and the file's MD5 checksum are on the jq wiki page:
    [X - Experimental Benchmarks](https://github.com/jqlang/jq/wiki/X---Experimental-Benchmarks).
