# splat

`splat` writes the top-level items of selected JSON arrays and objects
within one or more JSON documents as [JSON Lines](https://jsonlines.org/), one array item per line for arrays,
and one or two lines per key-value pair for objects, depending on
whether the `--kv` option is specified.  Other options modify this
behavior.

By default, only the top-level value of each JSON document is selected; in general, values
to be splatted can be specified using jq paths such as `.a[].b`, or
[JSON Pointers](https://www.rfc-editor.org/rfc/rfc6901) such as `/a/-/b`.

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

With `--scalars`, a scalar is written as itself instead of being skipped.

With `--paths` or `--array-paths`, every line has the form
[`<path><tab><value>`](#keeping-track-of-paths).

With `--csv`, an array of arrays is written as [CSV](#csv), one row for each inner array.
Strings are decoded, and then quoted in accordance with
[RFC 4180](https://www.rfc-editor.org/info/rfc4180). `--tsv` does the same with
[tab-separated values](#tsv). Both options require every element of the array to be an array:
see [Rows](#rows).

With `--entries`, every line has the form [`{"key":<key>,"value":<value>}`](#entries).

Only one of `-k`, `--keys`, `--paths`, `--array-paths`, `--entries`, `--csv` and `--tsv` can be
used. `--scalars` cannot be used with `--keys`, `--entries`, `--csv` or `--tsv`.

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

$ echo '{"a": [["x", 7, null, "", {"a": 1}]]}' | splat --csv .a -
"x",7,,"","{""a"":1}"
```

* **Splatting is lossless.** Values are copied verbatim except that
  whitespace between tokens is removed, so that each item fits on one
  line; numbers of any size or precision, string escapes such as
  `\u00e9`, and duplicate keys are copied unchanged.  The `--csv` and `--tsv` options
  then encode those values.[^csv]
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
splat [OPTIONS] POINTER FILE...
splat [OPTIONS] -p POINTER [-p POINTER]... [FILE]...

The pointer specifications can be interspersed with the OPTIONS.

Pointers:
  -p, --pointer POINTER  splat the values POINTER selects

OPTIONS:
  -k, --kv               write each object member as two lines: the key, then the value
      --keys             write only the keys of objects; arrays and scalars produce
                         nothing. Cannot be used with --scalars
      --paths            write the path to each item, a tab, and its value
      --array-paths      the same, with the path as an array of keys and indices
      --entries          write {"key":key,"value":value} for each member or element; the key
                         of an element is its index. Cannot be used with --scalars
      --csv              write each element of an array, which must itself be an array,
                         as a CSV row. Cannot be used with --scalars
      --tsv              the same, as tab-separated values
      --scalars          write a scalar as itself instead of skipping it
  -v, --verbose          describe on standard error what was written and what was not
  -h, --help             show help
  -V, --version          show the version
```

With no FILE, or with `-`, `splat` reads standard input. Arguments after `--` are not taken
as options, so `splat -- -k` reads a file named `-k`. A UTF-8 byte order mark at the beginning
of a file or of standard input is skipped.

## Selecting what to splat

A POINTER specifies which value or values to splat inside each input document:

```
$ splat .features citylots.json         # each element of the "features" array
$ splat .features - < citylots.json     # the same, from standard input
$ splat -p .features citylots.json      # the same, with -p
```

Pointers can be written in either of two notations, which may both be used:

| jq path | [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) | Values that are splatted |
|---|---|---|
| `.` | the empty string | the whole document |
| `.a` or `."a"` or `.["a"]` | `/a` | the value of the key `a` |
| `."b c/d"` | `/b c~1d` | the value of the key `b c/d` |
| `.a[0]` | `/a/0` | the first element of the array at `a` |
| `.[]` | `/-` | each element of the top-level array, by itself |
| `.a[].b` | `/a/-/b` | the value of `b` in each element of the array at `a` |

`splat` tells them apart by the first character.

* Without `-p`, a single argument is a FILE; if there are two or more, the first is the POINTER.
* When reading from standard input, either specify each pointer with `-p`, or give `-` as the
  FILE, e.g. `cat a.json | splat -p '.[]'` or `cat a.json | splat '.[]' -`
* We suggest using `.` to specify splatting the whole document, e.g.: `splat . a.json b.json`
* With `-p`, every argument is a FILE.
* `-p` may be repeated; the selected values are
  splatted in the order they occur in the input. Equivalent pointers,
  such as `.a` and `/a`, are treated as one. Otherwise, pointers that overlap (one could select
  a value inside, or the same as, the other's) are rejected, whatever the input.
  [CORRECTNESS.md](CORRECTNESS.md#overlapping-pointers) has the details.
* `.[]` and `/-` iterate over arrays only: each element is selected in turn, and then
  splatted by itself. In this, `splat` differs from jq, whose `.[]` also iterates over the
  values of an object; here, `[]` applied to an object selects nothing.
* Keys are compared character by character, after decoding escapes such as `\u00e9`. There
  is no Unicode normalization: `é` as a single character does not match `e` followed by a
  combining accent.
* If a key occurs more than once, every occurrence is followed.
* Array indices count from 0.
* It is not an error if a pointer selects nothing, whether because a key or an index is
  missing, or because a value is of another type: for example, when `.a` is applied to an
  array, or `.a.b` to `{"a": 5}`. There is then no output for that pointer, and the exit
  status is still 0.
* A selected scalar is skipped except that with `--scalars`, it is written instead, so
  nothing is lost if, say,
  the value associated with a key is sometimes an array and sometimes a single string:

  ```
  $ echo '[{"tags": "x"}, {"tags": ["y", "z"]}]' | splat --scalars -p '.[].tags'
  "x"
  "y"
  "z"
  ```

### jq paths

The paths that `splat` accepts are also paths in jq (version 1.7 or later): a `.` by itself,
or any sequence of `.name`, `."any key"`, `["any key"]`, `[N]` and `[]` that starts with `.`.
A `.` before a bracket is optional except at the beginning, so `.a[]` and `.a.[]` mean the same.

* A name without quotation marks consists of ASCII letters, digits and `_`, and does not
  begin with a digit. Other keys must be quoted, as in `."first-name"`.
* Between quotation marks, a key is written as in JSON, so `"` is `\"` and `\` is `\\`.
* Nothing else in jq is supported: no `|`, `?`, slices, negative indices, or spaces outside
  quotation marks.
* A path that contains brackets or quotation marks should be protected from the shell. In
  bash, zsh and most other Unix shells, single quotes will do: `splat '.a[]' file.json`

### JSON Pointers

* In a key, `~` is written `~0`, and `/` is written `~1`.
* A pointer does not say whether a number is an index or a key: `/0` selects the first
  element of an array, or the value of the key `0` in an object. Similarly, `-` is an
  ordinary key in an object. (In a jq path, these are distinct: `[0]` and `."0"`.)
* An index has no leading zeros, so `/01` selects nothing in an array. In an object, `01` is
  an ordinary key.

## Keeping track of paths

With `--paths` or `--array-paths`, every line of output has the form `<path><tab><value>`,
where the path says where in the document the value is. The two options differ only in how
the path is written:

| Option | Path | Example |
|---|---|---|
| `--paths` | a [jq path](#jq-paths) | `.orders[0].items[0]` |
| `--array-paths` | an array of keys and indices | `["orders",0,"items",0]` |

For example:

```
$ cat orders.json
{"orders": [{"id": "A", "items": ["x", "y"]}, {"id": "B", "items": {"z": 5}}]}

$ splat --paths '.orders[].items' orders.json
.orders[0].items[0]	"x"
.orders[0].items[1]	"y"
.orders[1].items.z	5

$ splat --array-paths '.orders[].items' orders.json
["orders",0,"items",0]	"x"
["orders",0,"items",1]	"y"
["orders",1,"items","z"]	5
```

The paths and values themselves never contain a tab character, so `cut -f1` extracts the
paths, and `cut -f2` the values.

A path written by `--paths` can be given to `splat` or jq to select the same value again:

```
$ jq '.orders[1].items.z' orders.json
5
```

The output of `--array-paths` is meant for further processing. jq, for example, can read it
as it is, and use the paths with `getpath` and `setpath`. This puts the values back in their
places:

```
$ splat --array-paths '.orders[].items' orders.json |
    jq -nc 'reduce inputs as $path (null; setpath($path; input))'
{"orders":[{"items":["x","y"]},{"items":{"z":5}}]}
```

A path does not say which file, or which of several documents in a file, it refers to.

## Entries

With `--entries`, every line is a JSON object with the same two keys:

```
$ echo '["x", [1, 2]] {"id-7": {"n": 1}, "id-8": {"n": 2}}' | splat --entries
{"key":0,"value":"x"}
{"key":1,"value":[1,2]}
{"key":"id-7","value":{"n":1}}
{"key":"id-8","value":{"n":2}}
```

This two-key format is the same as the one that jq's `to_entries` gives, and is
mainly useful for programs that read
[JSON Lines](https://jsonlines.org/) into a table, such as DuckDB and Polars.

* The key of an element is its index, starting from 0 in each array. It is a number, whereas
  the keys of JSON objects are strings.
* An entry does not say which of several selected values it comes from. For that, see
  [`--paths`](#keeping-track-of-paths).
* Scalars are skipped, since they have no keys.

## CSV

The `--csv` option is useful for importing large arrays into a spreadsheet or database table:

```
$ cat rows.json
{"data": [[1, "a \"b\"", null, ""], [2, "x, y", [3, "z"], true]]}

$ splat --csv .data rows.json
1,"a ""b""",,""
2,"x, y","[3,""z""]",true
```

Here is one way to ingest the rows into [DuckDB](https://duckdb.org/):

```
splat --csv .data rows.json |
  duckdb -c "FROM read_csv('/dev/stdin', header=false, delim=',', new_line='\n',
                           allow_quoted_nulls=false)"
```

If the first inner array consists of column names, use `header=true`. If the rows may differ
in length, add `null_padding=true, parallel=false`; otherwise, DuckDB reports an error.

| JSON | CSV |
|---|---|
| string | the text it stands for, always in quotation marks, with each `"` in it doubled |
| number, `true` or `false` | as in the source |
| `null` | an empty field |
| nested array or object | its JSON text, written in the same way as a string |

* When `--csv` is specified, each selected value must be a scalar or an
  array of arrays.  Scalars are skipped; if anything else is encountered,
  an error condition is raised and processing stops. See [Rows](#rows) for examples.
* Rows are written as they come, even if they differ in length, which `--verbose` reports.
* `[]` and `[null]` both produce an empty line.
* An unpaired surrogate such as `"\ud800"` stands for no character, so in a string it becomes
  U+FFFD (`�`). In a nested value, it is left as it is.
* A string may contain line breaks, so a row can take up more than one line.
* On all platforms, each row ends with a line feed (LF), rather than with the CRLF specified by
  RFC 4180.

[RATIONALE.md](RATIONALE.md) explains these choices, and what the options for DuckDB are for.

## TSV

`--tsv` is like `--csv`, but separates the values by tabs, and has its own rules for strings and
`null`:

```
$ splat --tsv .data rows.json
1	a "b"	\N	
2	x, y	[3,"z"]	true
```

| JSON | TSV |
|---|---|
| string | the text it stands for, except that a tab, line feed, carriage return or backslash in it is written as `\t`, `\n`, `\r` or `\\` |
| number, `true` or `false` | as in the source |
| `null` | `\N` |
| nested array or object | its JSON text, written in the same way as a string |

* These are the rules of PostgreSQL's `COPY` command and of ClickHouse's `TabSeparated` format,
  so both can read the output without any options.
* Every row takes up exactly one line, so programs such as `cut`, `sort` and `awk` can be used.
* A program that does not turn `\t` back into a tab, and so on, will read some strings
  incorrectly. DuckDB is one of them, which is why `--csv` will
  usually be the safer choice for DuckDB.
* `[]` and `[""]` both produce an empty line.

### Rows

`--csv` and `--tsv` write each item as a row, so each item must be an array. Adding one of these
options to a command that works without it can therefore cause an error:

```
$ splat <<< '[1,2]'
1
2

$ splat --tsv <<< '[1,2]'
splat: <stdin>: --tsv expects an array of arrays, but found a number at byte 1

$ splat --tsv <<< '[[1,2],[3,4]]'
1	2
3	4
```

If the rows are inside the items, jq can be used to extract and "box" each one, that is,
to put it in an array of its own. `splat` can then write the rows, with `\N` for `null` values:

```
$ splat <<< '[{"row":[1,null]},{"row":[3,4]}]' | jq -c '[.row]' | splat --tsv
1	\N
3	4
```

Similarly, if each line in a file is an array that is to be written as
a row in accordance with the same `\N` convention, the same boxing
technique can be used:

```
jq -c '[.]' rows.jsonl | splat --tsv
```

## Using `splat` with other programs

[COOKBOOK.md](COOKBOOK.md) has recipes for jq, DuckDB, Polars, pandas, PostgreSQL, ClickHouse
and various command-line tools, and advice on
[using Claude.ai](COOKBOOK.md#using-claudeai).

## Exploring a large document

`--keys` gives an idea of what is in a document, however large its values are, since they are
checked but not stored. Here are the top-level keys of a 190 MB file, and then the keys of the
objects in its `features` array, with the number of times each occurs:

```
$ splat --keys citylots.json
"type"
"features"

$ splat --keys '.features[]' citylots.json | sort | uniq -c
 206560 "geometry"
 206560 "properties"
 206560 "type"
```

For more detail, the items can be piped to
[schema.jq](https://gist.github.com/pkoppstein/a5abb4ebef3b0f72a6ed), which infers a
structural schema from them without having to hold them all in memory:

```
splat .features citylots.json | jq -n 'include "schema" {search: "."}; schema(inputs)'
```

This assumes that `schema.jq` is in the current directory.

## Verbose messages

Sometimes it is unclear whether `splat` wrote nothing because there
was nothing to write, or because of something like a mistyped pointer.
The `--verbose` option, which can be abbreviated to `-v`, can help the diagnosis.

```
$ cat orders.json
{"orders": [{"id": "A", "items": ["x", "y"]}, {"id": "B", "items": {"z": 5}}]}

$ splat -v '.orders[].item' orders.json
splat: orders.json: .orders[].item: selected nothing: found an object at .orders[], but nothing at .orders[].item
splat: orders.json: 0 items written

$ splat -v '.orders[].id' orders.json
splat: orders.json: .orders[].id: 2 scalars skipped (use --scalars to write scalars)
splat: orders.json: 0 items written
```

Any messages triggered by this option are brief, and are written to the standard error
output after each file has been read. They do not affect the output or the exit status.

## Exit status

| Status | Meaning |
|---|---|
| 0 | success, even if there is no output. This includes stopping early because the program reading the output has done so, as in `splat huge.json \| head` |
| 1 | a syntax error in the input, or an error in reading the input or writing the output |
| 2 | an error in the command line, such as an unknown option or an invalid pointer; no input is read |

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

See [NEWS.md](NEWS.md) for summaries of the changes each version introduced.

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

* Stephen Dolan and the authors of [jq](https://jqlang.org/).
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

[^csv]: See the CSV and TSV sections for details about possible lossiness.
