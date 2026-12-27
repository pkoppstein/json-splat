# splat

`splat` writes the top-level items of selected JSON arrays and objects
within one or more JSON documents as [JSON Lines](https://jsonlines.org/), one array item per line for arrays,
and one or two lines per key-value pair for objects, depending on
whether the `--kv` option is specified.  Other options modify this
behavior.

By default, only the top-level value of each JSON document is selected; in general, values
to be splatted can be specified using [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901).

The program is useful for JSON files that are too large to load comfortably:
memory use stays at about one item, however big the input.

```
$ echo '[1, {"a": [2, 3]}, "x"]' | splat
1
{"a":[2,3]}
"x"
```

In [jq](https://jqlang.org/) terms, `splat` applied to a JSON array is essentially equivalent to `jq -c '.[]'` but without reading
the whole document into memory; it is much faster than jq's streaming idiom:
`jq -cn --stream 'fromstream(1|truncate_stream(inputs))'`.

## What it does

| Top-level value | By default | With `-k` | With `--keys` |
|---|---|---|---|
| array | each element, one per line | the same | nothing |
| object | each key-value pair as a single-key object, one per line | each key-value pair as two lines: the key, then the value | each key, one per line |
| scalar (string, number, `true`, `false`, `null`) | nothing: it is checked and skipped | the same | nothing |

With `--scalars`, alone or with `-k`, a scalar is written as itself instead of being skipped.
`--keys` cannot be used with `-k` or `--scalars`.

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

$ echo '{"a": 1, "b": [2]}' | splat --keys
"a"
"b"

$ echo '["x"] 7 {"a": 1}' | splat --scalars
"x"
7
{"a":1}
```

* **Lossless.** Items are copied verbatim except that whitespace between tokens 
  is removed so that each item fits on one line. Numbers of any size or precision, string
  escapes such as `\u00e9`, and duplicate keys come through unchanged.
* **Several values.** `splat` processes successive top-level values in order,
  whether the input is JSON Lines or concatenated JSON, but note that within a file, 
  two values should be separated with whitespace unless one is a string, object, or array.
  For example, `1[2]`, `{}[]` and `"a""b"` are valid. `12` is one number,
  `1 2` is two, and `01`, `1-2` and `truefalse` are errors.
* **Validation.** The input is checked against the JSON grammar as it is read. On a
  syntax error, `splat` reports the byte offset and exits with status 1; items before the
  error have already been written. Any error ends the run.
  After scanning a top-level number, boolean, or `null`, `splat` checks
  the next byte. An ASCII letter, digit, `+`, `-` or `.` at that point causes an error
  and, if `--scalars` has been specified, the value is withheld.
  Thus `1x` and `1?` both cause errors, but with `--scalars`, only `1?` produces the line `1`.
* **Pipes.** `splat huge.json | head` stops quietly when `head` exits.

## Usage

```
splat [OPTIONS] [FILE]
splat [OPTIONS] POINTER FILE ...
splat [OPTIONS] -p POINTER [-p POINTER ...] [FILE ...]

  -p, --pointer POINTER  splat the values POINTER selects; may be repeated
  -k, --kv               write each object member as two lines: the key, then the value
      --keys             write only the keys of objects; arrays and scalars produce
                         nothing. Cannot be used with -k or --scalars
      --scalars          write a scalar as itself instead of skipping it; may be used
                         with -k, but not with --keys
  -h, --help             show help
  -V, --version          show the version
```

With no FILE, or with `-`, `splat` reads standard input. Arguments after `--` are not taken
as options, so `splat -- -k` reads a file named `-k`. A UTF-8 byte order mark at the beginning
of a file or of standard input is skipped.

### Exit status

| Status | Meaning |
|---|---|
| 0 | success, even if there is no output. This includes stopping early because the program reading the output has done so, as in `splat huge.json \| head` |
| 1 | a syntax error in the input, or an error in reading the input or writing the output |
| 2 | an error in the command line, such as an unknown option or an invalid pointer; no input is read |

## Selecting what to splat

[JSON Pointers](https://www.rfc-editor.org/rfc/rfc6901) can be used to
specify which value or values to splat inside each input document:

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
  then splatted by itself. The following table shows, in jq's notation, which values are
  splatted, assuming that each `-` is applied to an array:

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
* Array indices count from 0 and have no leading zeros, so `/0` selects the first element of
  an array, but `/01` selects nothing. For an object, `01` is an ordinary key.
* It is not an error if a pointer selects nothing, whether because a key or an index is
  missing, or because a value is of another type: for example, when `/a` is applied to an
  array, or `/a/b` to `{"a": 5}`. There is then no output for that pointer, and the exit
  status is still 0.
* A selected scalar is skipped except that with `--scalars`, it is written instead, so
  nothing is lost if, say,
  `tags` is sometimes an array and sometimes a single string:

  ```
  $ echo '[{"tags": "x"}, {"tags": ["y", "z"]}]' | splat --scalars -p /-/tags
  "x"
  "y"
  "z"
  ```

## Exploring a large document

`--keys` gives an idea of what is in a document, however large its values are, since they are
checked but not stored. Here are the top-level keys of a 190 MB file, and then the keys of the
objects in its `features` array, with the number of times each occurs:

```
$ splat --keys citylots.json
"type"
"features"

$ splat --keys /features/- citylots.json | sort | uniq -c
 206560 "geometry"
 206560 "properties"
 206560 "type"
```

For more detail, the items can be piped to
[schema.jq](https://gist.github.com/pkoppstein/a5abb4ebef3b0f72a6ed), which infers a
structural schema from them without having to hold them all in memory:

```
splat /features citylots.json | jq -n 'include "schema" {search: "."}; schema(inputs)'
```

This assumes that `schema.jq` is in the current directory.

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

On Linux, `splat` was able to process a 900 MB array when confined to 4 MB of memory
(`ulimit -v 4000`), including the memory for the program itself.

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
* jq's [`--stream` option](https://jqlang.org/manual/#streaming).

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
