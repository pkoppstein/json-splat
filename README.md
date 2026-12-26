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
| scalar (string, number, `true`, `false`, `null`) | nothing: it is checked and skipped; or, with `--scalars`, the scalar itself |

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
  error have already been written. Any error ends the run.
* **Pipes.** `splat huge.json | head` stops quietly when `head` exits.

## Usage

```
splat [OPTIONS] [FILE]
splat [OPTIONS] POINTER FILE ...
splat [OPTIONS] -p POINTER [-p POINTER ...] [FILE ...]

  -p, --pointer POINTER  splat the values POINTER selects; may be repeated
  -k, --kv               write each object member as two lines: the key, then the value
      --scalars          splat a scalar as itself instead of skipping it
  -h, --help             show help
  -V, --version          show the version
```

With no FILE, or with `-`, `splat` reads standard input.

## Selecting what to splat

A [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) selects a value inside each
input document to splat instead of the top level:

```
$ splat /features citylots.json         # each element of the "features" array
$ splat /features - < citylots.json     # the same, from standard input
$ splat -p /features citylots.json      # the same, with -p
```

* With one argument, it is a FILE. With two or more, the first is the POINTER, so to
  splat several whole files use `''`, the pointer to the whole document:
  `splat '' a.json b.json`.
* With `-p`, every argument is a FILE. `-p` may be repeated; the selected values are
  splatted in the order they occur in the input. Pointers that overlap (one could select
  a value inside, or the same as, the other's) are rejected.
* The token `-`, when applied to an array, iterates over it: each element is selected in
  turn. For an object, `-` is an ordinary key, as in RFC 6901. Each selected value is
  then splatted by itself. In jq's notation, when `-` is applied to an array:

  | Pointer | Values that are splatted |
  | --- | --- |
  | `/a` | `.a` |
  | `/-` | `.[]` |
  | `/a/-` | `.a[]` |
  | `/-/tags` | `.[].tags` |

* Keys are compared character by character, after decoding escapes such as `\u00e9`. As
  RFC 6901 specifies, there is no Unicode normalization: `é` as a single character does
  not match `e` followed by a combining accent.
* If a key occurs more than once, every occurrence is followed.
* A pointer that selects nothing produces nothing, and a selected scalar is skipped,
  as at the top level. With `--scalars`, it is written instead, so nothing is lost if, say,
  `tags` is sometimes an array and sometimes a single string:

  ```
  $ echo '[{"tags": "x"}, {"tags": ["y", "z"]}]' | splat --scalars -p /-/tags
  "x"
  "y"
  "z"
  ```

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
| `splat jeopardy.json` | 0.12 s | 2.4 MB |
| `jq -c '.[]' jeopardy.json` (jq 1.8.2) | 1.4 s | 239 MB |
| `jq -cn --stream 'fromstream(1\|truncate_stream(inputs))' jeopardy.json` | 6.3 s | 2.3 MB |
| `jm jeopardy.json` | 5.0 s | 34 MB |
| `jm.py jeopardy.json` | 3.7 s | 18 MB |

And on `citylots.json`[^citylots] (a 189.8 MB GeoJSON object whose `features` array holds 206,560 objects):

| Command | Elapsed | Peak memory |
|---|---|---|
| `splat /features citylots.json` | 0.50 s | 2.5 MB |
| `jq -c '.features[]' citylots.json` | 6.2 s | 2.3 GB |
| `jq -cn --stream 'fromstream(2\|truncate_stream(inputs\|select(.[0][0]=="features")))' citylots.json` | 60.5 s | 4.1 MB |
| `jm --pointer=/features citylots.json` | 8.8 s | 35 MB |
| `jm.py -i features.item citylots.json` | 10.3 s | 21 MB |

Peak memory is that of the largest process in the pipeline.

[jm and jm.py](https://github.com/pkoppstein/jm) were run with PHP 8.3 and JSON Machine 1.2.8,
and with Python 3.13 and ijson 3.6.0, respectively.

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

## Tests

```
cargo test --release
```

See  [CORRECTNESS.md](CORRECTNESS.md) for the guarantees that splat is intended to honor,
and how conformance is tested.

## Limitations and plans

* Strings are not checked for valid UTF-8: invalid bytes are copied through unchanged.

## See also

* [jm and jm.py](https://github.com/pkoppstein/jm), scripts with the same purpose, built on PHP's
  JSON Machine and Python's ijson respectively.
* jq's `--stream` option.

## Acknowledgements

* Pointers follow [RFC 6901](https://www.rfc-editor.org/rfc/rfc6901) (JavaScript Object
  Notation (JSON) Pointer, April 2013).
* The use of `-` as a wildcard matching every array index comes from
  [JSON Machine](https://github.com/halaxa/json-machine), by way of
  [jm](https://github.com/pkoppstein/jm).
* The format of `tests/splat.test` is modelled on jq's `tests/jq.test`.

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

[^citylots]: San Francisco's city lots as GeoJSON, from
    [zemirco/sf-city-lots-json](https://github.com/zemirco/sf-city-lots-json).
