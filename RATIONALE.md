# Rationale

This file explains why some things in `splat` are as they are. What they do is described in
[README.md](README.md), and what is guaranteed in [CORRECTNESS.md](CORRECTNESS.md).

## `--csv` and `--tsv`

### Why are there such options?

Large JSON files often consist mainly of a table: an array of rows, each of them a small
array. DuckDB, for one, can read such a file, but its `read_json()` puts each row into a single
column and, as far as we know, cannot be told to do otherwise. (An array inside an object is a further problem:
by default, DuckDB gives up if the object is larger than 16 MB.) `read_csv()`, on the other
hand, splits the rows into columns, names them, and works out their types.

The usual way to convert the rows is `jq -r '@csv'` or `jq -r '@tsv'`, but jq is then by far
the slowest part. It took 5.5 seconds to load 3 million rows of 4 values into DuckDB by way of
`splat` and jq's `@tsv`, and 0.8 seconds with `splat --csv`.

These options came one at a time: `--csv` first, for the sake of DuckDB, and `--tsv` later. What
is said below of CSV applies to TSV as well, unless it is about quotation marks or `null`.

### Why does `splat` depart from copying values verbatim?

Because in CSV, a string such as `"caf\u00e9"` has to become `café` to be of any use: a program
that reads CSV knows nothing of JSON's escapes. Everything else is still copied: numbers keep
all their digits, and nested values remain JSON.

### Why both CSV and TSV?

There is an accepted way for a CSV field to contain any character, including commas, line
breaks and quotation marks: put it in quotation marks, and double those inside it. Hence most
programs that load tables can read CSV.

For tab-separated values, there are two conventions. In one of them, a value simply cannot contain a
tab or a line break. In the other, which `--tsv` and jq's `@tsv` follow, these are written as
`\t` and `\n`, but some programs, including DuckDB, do not turn them back. For programs that
do, TSV has some advantages:

* `null` is `\N`, which cannot be confused with an empty string or any other.
* Every row is a single line, whatever its strings contain. A CSV row may not be, so `sort` and
  `awk`, for example, cannot be relied on to keep it together.
* It can be faster to read. PostgreSQL loaded 1.5 million rows of 5 values in 0.70 seconds as
  TSV, and in 0.86 seconds as CSV.

### Why not objects, which DuckDB reads well?

Converting `[1,"a"]` to `{"id":1,"name":"a"}` would have kept the output as JSON, but someone
would have to supply the names, and every row would repeat them. For 20,000 rows of 1,000
values, that made the data almost three times as large (376 MB rather than 136 MB), and it took
DuckDB 5.7 seconds to load, rather than 3.4 seconds.

### Why are all strings in quotation marks, even when they need not be?

So that nothing is lost. `"12"` and `12` remain distinct in the CSV, as do `"null"`, `""` and
`null`. It also keeps the rule simple. (Whether a program makes use of the distinction is
another matter. DuckDB does not take quotation marks into account when it works out the type
of a column.)

### Why is `null` an empty field?

It is the nearest thing to null that CSV has, and jq's `@csv` does the same. (DuckDB, unless
told otherwise, reads `""` as null as well.)

### Why are nested values written as JSON?

CSV has no way to represent them, and the alternatives were to stop with an error or to lose
information. As JSON text, they can still be used: in DuckDB, for example, with `::JSON` or
the `->>` operator.

### Why are rows of different lengths not an error?

Because they may be intended, and DuckDB, for one, can deal with them, given
`null_padding=true`. According to [RFC 4180](https://www.rfc-editor.org/info/rfc4180),
however, "Each line should contain the same number of fields throughout the file", so
`splat --verbose` will report when that is not the case.

### Why does `splat` have its own code for writing CSV?

Because it needs very little: apart from decoding strings, which `splat` has to do for keys
anyway, there is only the rule about quotation marks. It is reading CSV that is difficult. In
this way, `splat` still does not depend on anything outside Rust's standard library.

### Suggested options for DuckDB's read_csv()

These are the options suggested for consideration when using DuckDB 2.0:

```
FROM read_csv('/dev/stdin', header=false, delim=',', new_line='\n', allow_quoted_nulls=false)
```

* `header=false`: otherwise, DuckDB sometimes takes the first row for column names, so that it
  is missing from the data.
* `delim=','`: otherwise, if one of the first 20,000 or so rows differs in length from the rest,
  DuckDB may conclude that commas do not separate the values, and read every row as a single
  value, without any warning. With this option, it reports an error.
* `new_line='\n'`: otherwise, DuckDB may refuse the data if any string contains a carriage
  return.
* `allow_quoted_nulls=false`: otherwise, `""` is read as null.

If the rows may differ in length, two more are needed:

* `null_padding=true`: missing values at the end of a row are then read as null.
* `parallel=false`: otherwise, DuckDB does not allow `null_padding` if any string contains a
  line break.

See CORRECTNESS.md for [testing](CORRECTNESS.md#tests) with DuckDB.

## `--entries`

### Why is it needed, when by default each member is written as an object?

By default, the member `"id-7": 5` becomes `{"id-7":5}`. That is concise, and convenient for jq, but
programs that read JSON Lines into a table take `id-7` to be the name of a column. Given a
million members with different keys, Polars 2.2 took 8.2 seconds and 3.7 GB of memory to create a
table with 100 columns, and ignored the other keys without saying so. As entries, it read the same data
correctly in 0.3 seconds.

### Why are arrays treated in the same way?

So that every line has the same form, whatever is splatted.
In particular, every line is a JSON object, which some programs insist on, and has the index of the
element, which is otherwise available only with `--paths` or `--array-paths`.
