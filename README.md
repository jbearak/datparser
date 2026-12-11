# datparser

datparser is an R package with one function, `read_fixed_width()`. It
reads fixed-width text data through the SAS setup file (`.sas`) that
describes it, and returns a tibble. CDC publishes the National Survey
of Family Growth (NSFG) this way for every cycle from 1973 to
2017-2019; the reader was written for those files and checked against
all 21 female respondent and pregnancy files
([how](#tests-and-the-oracle)).

From the setup it takes:

- each variable's columns, from `INPUT`;
- variable labels, from `LABEL`;
- value labels, from `PROC FORMAT` and `FORMAT`;
- record-type selection, such as
  `INPUT rec_type 1 @; IF rec_type < 5 THEN DELETE; ELSE INPUT ...`;
- missing-value recodes, such as `IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;`.

The codes stay numbers, with the labels in attributes that haven
understands. The reading is done in Rust (`src/rust`). It reads a
million-record file about seven times as fast as asciiSetupReader, and
a 3,000-column file over twenty times as fast
([Speed and memory](#speed-and-memory)).

Contents: [Install](#install) ·
[Read a file](#read-a-file) ·
[Missing-value recodes](#missing-value-recodes) ·
[Setups in several files](#setups-in-several-files-and-commented-out-formats) ·
[Commented-out recodes](#commented-out-recodes) ·
[What the reader understands](#what-the-reader-understands) ·
[Warnings and errors](#warnings-and-errors) ·
[Speed and memory](#speed-and-memory) ·
[Reading the NSFG](#reading-the-nsfg) ·
[Troubleshooting](#troubleshooting) ·
[Other packages](#other-packages) ·
[Tests](#tests-and-the-oracle)

## Install

From GitHub, which builds the package from source:

```r
remotes::install_github("jbearak/datparser")
```

Or install a release from the package repository on GitHub Pages,
which holds the latest tagged release: binaries for macOS (arm64) and
Windows (x86_64), which need no Rust toolchain, and the source
package.

```r
install.packages("datparser", repos = c("https://jbearak.github.io/datparser", getOption("repos")))
```

On Ubuntu 24.04 (x86_64), binaries are under a path for the R version:

```r
install.packages("datparser", repos = c(
  sprintf("https://jbearak.github.io/datparser/bin/linux/noble-x86_64/%s", getRversion()[, 1:2]),
  getOption("repos")
))
```

Building from source needs Rust's `cargo` and `rustc` on the `PATH`
(see <https://rustup.rs>). The build does not use the network. On
Windows, R builds with Rtools, so Rust needs the GNU target:
`rustup target add x86_64-pc-windows-gnu`.

datparser imports rlang, tibble, tidyselect, stats, and utils.

## Read a file

This writes a small setup and data file and reads them:

```r
library(datparser)

writeLines(c(
  "PROC FORMAT;",
  "  VALUE kidsf 0='(0) None' 98='(98) DK' 99='(99) Not ascertained';",
  "DATA;",
  "INPUT ID 1-3 KIDS 4-5;",
  "LABEL KIDS = 'Number of children';",
  "IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;",
  "FORMAT KIDS kidsf.;"
), "survey.sas")
writeLines(c("001 2", "00298", "00399", "004 0"), "survey.dat")

df <- read_fixed_width("survey.dat", "survey.sas")
df
#> # A tibble: 4 × 2
#>      ID  KIDS
#>   <int> <int>
#> 1     1     2
#> 2     2    NA
#> 3     3    NA
#> 4     4     0
attr(df$KIDS, "label")
#> [1] "Number of children"
attr(df$KIDS, "labels")
#> (0) None 
#>        0
```

Columns are plain R vectors. A variable label is the attribute
`label`. A numeric column with value labels has the attribute
`labels`: the codes, named by their text, in code order. The labels of
98 and 99 are gone because the setup recodes those codes to missing;
[Missing-value recodes](#missing-value-recodes) shows how to keep them.

The attributes survive `filter()` and `arrange()` but not `x[i]` or
`bind_rows()`. For haven's class, or for factors:

```r
haven::labelled(df$KIDS, attr(df$KIDS, "labels"), attr(df$KIDS, "label"))
#> <labelled<integer>[4]>: Number of children
#> [1]  2 NA NA  0
#>
#> Labels:
#>  value    label
#>      0 (0) None
read_fixed_width("survey.dat", "survey.sas", factors = TRUE)$KIDS
#> [1] 2        <NA>     <NA>     (0) None
#> attr(,"label")
#> [1] Number of children
#> Levels: (0) None 2
```

`factors = TRUE` turns each column with a value label on at least one
code that is not missing into a factor. Its levels are the labelled
codes and the other values read, in order of value; codes with the same
label share a level.

Numeric columns are integers when every value, in every record the
setup keeps, is a whole number from -2,147,483,647 to 2,147,483,620,
and doubles otherwise. A column that holds tagged NAs (below) in the
rows returned is a double, so a column's type can depend on `skip` and
`n_max`. String columns are character, with `""` for a blank field.
Columns past the end of a short record read as blank, which is `NA`
for a number.

`col_select` takes column names or a tidyselect expression, and the
columns come back in the order selected. Predicates such as
`where(is.numeric)` are an error: columns are chosen before their
values are read. The reader scans only those
columns (and the fields the setup's statements need), and warns about
bad numbers only in them; the setup's own
warnings and the check for short records still cover every column.
`skip` and `n_max` count the records the setup keeps, and limit the rows
returned, not the scan.

In R, `?read_fixed_width` documents every argument, and `?datparser`
lists the other help pages.

## Missing-value recodes

`recodes` says what to do with the setup's recodes:

- `"setup"` (the default) applies them as written. A code recoded to
  `.` becomes `NA`, and its value label is dropped. A code recoded to
  `.A` to `.Z` becomes a tagged NA, as haven makes them, and its label
  moves to it (codes sent to the same letter share one label, their
  texts joined by `" / "`).
- `"tagged"` keeps the reason each value is missing. For each variable,
  the codes recoded to `.` become the tagged NAs `.a`, `.b`, ... in the
  order the setup names them, and each code's value label moves to its
  letter. Letters the setup assigns itself are not reused.
- `"none"` ignores the recodes, so the codes stay numbers.

```r
df <- read_fixed_width("survey.dat", "survey.sas", recodes = "tagged")
haven::na_tag(df$KIDS)                   # NA "a" "b" NA
is.na(df$KIDS)                           # FALSE TRUE TRUE FALSE
attr(df$KIDS, "labels")                  # (0) None = 0, (98) DK = NA, (99) Not ascertained = NA
haven::na_tag(attr(df$KIDS, "labels"))   # NA "a" "b"

read_fixed_width("survey.dat", "survey.sas", recodes = "none")$KIDS  # 2 98 99 0
```

A letter means what that variable's labels say. Here `.a` is 98, "DK";
in a variable whose setup recodes 97 "Refused" first, `.a` is
"Refused". If the setup itself sends some of a variable's codes to
`.A` to `.Z`, those letters are skipped. If a variable recodes more
distinct codes to `.` than it has letters free, `recodes = "tagged"`
stops with an error; use `"setup"` for it.

Only statements of the form `IF (X = a OR X = b ...) THEN X = .;` or
`IF X IN (a, b ...) THEN X = .;` (or `.A` to `.Z`) on one numeric
variable count as recodes. Other `IF`
statements, such as `IF X >= 97 THEN X = .;`, run under every mode.

`factors = TRUE` turns into factors only the columns with a value label
on a code that is not missing. A factor cannot hold tagged NAs, so in
those columns they become plain `NA`, with a warning of class `datparser_extended_missing` unless
`warn_extended_missing = FALSE`. To keep the reasons in a factor, read
with `factors = FALSE` and use
`haven::as_factor(haven::labelled(x, attr(x, "labels")))`.

`?datparser_missing` has the details.

## Setups in several files, and commented-out formats

CDC's 2002 setups come in three files (`2002FemPregInput.sas`,
`2002FemPregVarLabel.sas`, `2002FemPregValueLabel.sas`). Give `setup`
the paths in that order and they are read as one setup. A statement
may not run from one file into the next, and errors and warnings name a
file by its place (`"file 2 line 8"`).

```r
writeLines(c("DATA;", "INPUT ID 1-3 KIDS 4-5;", "RUN;"), "input.sas")
writeLines(c(
  "PROC FORMAT;",
  "  VALUE kidsf 0='(0) None' 98='(98) DK';",
  "RUN;",
  "FORMAT KIDS kidsf.;"
), "labels.sas")
df <- read_fixed_width("survey.dat", c("input.sas", "labels.sas"), recodes = "none")
attr(df$KIDS, "labels")  # (0) None = 0, (98) DK = 98
```

From 2006-2010 on, CDC puts the `PROC FORMAT` step and the `FORMAT`
statement each in a block comment (`/* ... */`), so that SAS users
without CDC's format catalog can run the file. The value labels are
still there, so by default a comment that holds nothing but a
`PROC FORMAT` step or a `FORMAT` statement is read as code. A comment
that only mentions them stays a comment. `commented_formats = FALSE`
reads no such comment as code, and those files then have no value
labels:

```r
writeLines(c(
  "/*", "PROC FORMAT;", "  VALUE kidsf 0='(0) None' 98='(98) DK';", "*/",
  "DATA;", "INPUT ID 1-3 KIDS 4-5;",
  "/*", "FORMAT KIDS kidsf.;", "*/"
), "commented.sas")
attr(read_fixed_width("survey.dat", "commented.sas", recodes = "none")$KIDS, "labels")
# (0) None = 0, (98) DK = 98
attr(read_fixed_width("survey.dat", "commented.sas", recodes = "none",
                      commented_formats = FALSE)$KIDS, "labels")
# NULL
```

## Commented-out recodes

Some setups leave their missing-value recodes for the user to turn on,
in a comment:

```sas
* USER-DEFINED MISSING VALUES RECODE TO SAS SYSMIS;
/*
IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;
*/
```

By default these stay comments, so the codes stay numbers.
`include_commented_recodes = TRUE` applies them as if they were code,
and `recodes` still decides what they become (`NA`, a tagged NA, or,
with `"none"`, nothing changes). asciiSetupReader applies such rules by
default; its `missing_values = "active"` leaves them out, as this
package's default does.

```r
writeLines(c(
  "DATA;", "INPUT ID 1-3 KIDS 4-5;",
  "/*", "IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;", "*/"
), "commented-recodes.sas")
read_fixed_width("survey.dat", "commented-recodes.sas")$KIDS          # 2 98 99 0
read_fixed_width("survey.dat", "commented-recodes.sas",
                 include_commented_recodes = TRUE)$KIDS               # 2 NA NA 0
```

A comment supplies recodes only if it is a block comment between
statements or a `* ... ;` comment statement, comes after the DATA
step's `INPUT`, and holds nothing but rules that set a variable to
missing. A comment that also holds prose, a starred line, `DO`,
`ELSE` or other SAS stays a comment, with a warning if it held such a
rule, so an example or a rule inside a commented-out `DO` block never
runs. Each rule runs as it would uncommented: a recode as a recode, and
any other (a range such as `X >= 97`, a test of another variable, a
string set to blank) under `"setup"` and `"tagged"`, giving a plain
`NA`, the letter it names, or `""` for a string. With `"none"` no
commented rule runs. A
rule naming a variable that `INPUT` does not define is skipped with a
warning. A live recode of the same code
wins over a commented one. A commented rule that the setup's order of
statements, or (under `"tagged"`) the letters `.a` to `.z`, cannot take
is skipped with a warning, so asking for commented recodes never makes
a read fail. Under `"tagged"`, commented codes take letters in setup
order among the live ones, so a live code's letter can change.

## What the reader understands

The reader does not run SAS. It reads the statements that describe a
fixed-width file and the few kinds of data-step code that survey
setups use. `?datparser_setup` has the full list.

| Statement | Read as |
|---|---|
| `INPUT name [$] start[-end] ...` | Each variable's columns; `$` for a string. Columns may overlap; two ranges that run into each other, neither inside the other, get a warning. Every `INPUT` reads the same record; one after an `INPUT` with no trailing `@`, where SAS would read the next record, gets a warning. |
| `INFILE ... LRECL=n RECFM=F` | `RECFM=F` or `FB`: records of `n` bytes with no line breaks. Otherwise records are lines and `LRECL` cuts them. `FIRSTOBS`, `OBS`, `DLM`, `DLMSTR`, `DELIMITER`, `DSD` and `EXPANDTABS` are ignored with a warning. |
| `IF cond THEN DELETE;` `ELSE INPUT ...;` | Record selection, before `skip` and `n_max` count. |
| `IF cond THEN X = value;` | Runs: recodes as `recodes` says; other assignments under every mode, if the order rules allow them. |
| `X = INPUT(S, w.);` | A number made from the first `w` bytes of a string variable. |
| `LABEL` | Variable labels. A blank label (`X = ' '`) takes the label away. |
| `PROC FORMAT; VALUE ...;` and `FORMAT` | Value labels on whole numbers and `.A` to `.Z`. The last `FORMAT` to name a variable decides its labels, as in SAS. A width after a format's name (`yn8.`) is allowed. |
| `RUN`, `QUIT` | End a `PROC` step, without a warning; they do not end the data step. |
| `DATA` | Starts the data step. Every DATA step is read into one data set, so a `DATA` after an `INPUT` gets a warning. |
| `LIBNAME`, `OPTIONS`, `TITLE`, `FILENAME`, a number's `LENGTH` | Ignored, without a warning (`TITLE = ...` and the like are assignments). A number's `LENGTH` warns when a value read needs more bytes than it gives. |

A condition compares an `INPUT` variable with a number, a quoted string
or a missing value (`=`, `^=`, `~=`, `<`, `<=`, `>`, `>=`, or `EQ`,
`NE`, `LT`, `LE`, `GT`, `GE`) or with a list (`X IN (98, 99)`), and
joins comparisons with `AND` (`&`), `OR` (`|`) and parentheses.

Skipped with a warning: other procedures, `VALUE` ranges (`1-5`),
`OTHER`, `LOW` and `HIGH`, character formats, `NOT IN`, other
assignments, statements such as `DROP`, `KEEP` or `ARRAY`, and data set
options such as `DATA x(KEEP=A);`.

**`DO` blocks are not skipped as a whole.** The reader skips
`IF A = 1 THEN DO;` and `END;` with a warning, but reads the statements
between them on their own, so an `IF B = 9 THEN B = .;` inside runs on
every record, whatever `A` is. If a setup's warnings mention `DO`,
check those variables, or rewrite the block as
`IF A = 1 AND B = 9 THEN B = .;`.

A read stops with an error at an `INPUT` form other than column input
(pointer controls such as `@10`, informats such as `X 8.2`, list
input), a setup with no `INPUT`, a name read both as a string and as a
number, a quoted string that is not closed, `RECFM=F` or `FB` without
a positive `LRECL`, a data file that is not whole records of that
length, or a
data-step order the reader cannot run in setup order, such as a
condition that reads a variable an earlier statement assigned.
`?datparser_setup` lists them all.

Columns count bytes. Setup and data files are read as UTF-8 when the
whole file is valid UTF-8, and as Windows-1252 otherwise; the setup's
text in conditions and assignments follows the data file's encoding. A
file of UTF-8 with a few other bytes is read as Windows-1252 whole, so
its UTF-8 characters come out garbled; it gets a warning.

## Warnings and errors

Statements the reader does not run, such as other data-step code or a
range in `VALUE`, are skipped with one warning of class
`datparser_fixed_width_warning`. It shows up to eight messages, each
cut to 100 characters; the tibble's `warnings` attribute lists them all
in full, and is `NULL` when there were none. The same warning reports
fields that are not numbers (read as `NA`), records shorter than the
setup's last column, names that `LABEL`, `FORMAT` or `IF` use but
`INPUT` does not define, and a read that keeps no record. Those checks
look at every record the setup keeps, not only the rows returned. The
messages about the data come first, in the warning and the attribute,
so that a setup with many warnings of its own cannot hide them. The
attribute lists at most 1,000, and the setup's keep up to half of
those places, so many about the data cannot hide the setup's either.

```r
writeLines(c("DATA; INPUT ID 1-3 KIDS 4-5;", "KEEP ID KIDS;"), "keep.sas")
df <- read_fixed_width("survey.dat", "keep.sas")
#> Warning message:
#> The setup file was read with warnings:
#> • skipped line 2: KEEP ID KIDS;
attr(df, "warnings")
#> [1] "skipped line 2: KEEP ID KIDS;"

# Silence it, keeping the messages in the attribute:
df <- withCallingHandlers(
  read_fixed_width("survey.dat", "keep.sas"),
  datparser_fixed_width_warning = function(w) invokeRestart("muffleWarning")
)
```

A `LENGTH` statement for numbers, which only sets how SAS stores them,
is skipped without a warning, unless a value read needs more bytes
than it gives. A variable label with stray quotes
inside it, such as `X = "WHETHER " SAME AS LAST MONTH" WAS ANSWERED"`
in CDC's 2011-2013 to 2015-2017 setups, is read from its first quote
to its last, without a warning. A value label with stray quotes, such
as `2 = ""DAY AFTER" PILL"` as in one of CDC's 2002 setups, is read
from its first quote to the last on its line, with a warning, when the
rest of that line has no `=` and ends with a quoted string; the next
value keeps its own label.

An error stops the read, and nothing comes back. The reader's errors
have no class of their own; catch them with `tryCatch(..., error = )`.
Most errors about a setup statement name its line, and the file when
there are several:

```r
writeLines("DATA; INPUT ID 1-3 @10 AGE 2.;", "pointer.sas")
tryCatch(read_fixed_width("survey.dat", "pointer.sas"), error = conditionMessage)
#> [1] "setup line 1: INPUT form not supported at \"@ 10 AGE 2.\": only column input (name [$] start-end) is read"
```

A `col_select` naming a column the setup lacks gives tidyselect's
error instead. `?datparser_conditions` lists every kind of warning and
error.

## Speed and memory

`scripts/bench-fixed-width.R` reads two synthetic files and keeps the
best of three runs. The long file repeats the 200 records of
`compat/fixed_width/synthetic.dat` to a million; the wide file has
10,000 records of 3,000 labelled two-digit variables, about the shape
of an NSFG respondent file. On an Apple M-series Mac with R 4.6.2:

| Reader | Work done | Long: 1,000,000 × 31, 63 MB | Wide: 10,000 × 3,000, 60 MB |
|---|---|---|---|
| `datparser::read_fixed_width()` | setup, values, labels, recodes | 0.22 s | 0.17 s |
| the same, 5 columns with `col_select` | setup, values, labels, recodes | 0.06 s | 0.02 s |
| `asciiSetupReader::read_ascii_setup()` 3.0.0 | setup, values, labels, recodes | 1.60 s | 3.88 s |
| `readr::read_fwf()` 2.2.0 | values only | 0.16 s | 1.06 s |

datparser and asciiSetupReader read the column positions from the setup
and also apply its labels and recodes. readr does not read the setup:
the script supplied the column positions before timing `read_fwf()`,
and it returns only the values, with no variable labels, value labels
or missing-value recodes. Its row is a baseline for parsing the text
alone.

The reader holds in memory the whole data file, an index of its records
(24 bytes each), the text of every kept record for each string column
selected, and the columns it returns. `col_select` cuts both the scan
and the columns returned. `skip` and `n_max` cut only the columns
returned. Every kept record is still scanned. Peak memory above R's own
use, from the same script:

| Read | Long | Wide |
|---|---|---|
| full | 288 MB | 255 MB |
| `n_max = 0` | 147 MB | 89 MB |
| 5 columns | 133 MB | 87 MB |

Large files are read on several threads, by default at most three (on
x86, half the processor count, up to three). Small scans use one. The
environment variable `DTA_THREADS`, named for dta-parser, where the
reader began, sets the most it may use, up to the processor count;
`DTA_THREADS=1` uses one.

## Reading the NSFG

CDC's setup files are at
<https://ftp.cdc.gov/pub/Health_Statistics/NCHS/Datasets/NSFG/sas/> and
the data files one directory up. For 2017-2019:

```r
resp <- read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas")
```

Earlier cycles name their files less regularly (`1976NSFGData.dat`
goes with both `1976FemRespSetup.sas` and `1976PregSetup.sas`);
`?datparser_nsfg` has a table pairing every setup with its data
file.

- 1976 and 1982 keep respondent and pregnancy records in one data
  file. Read it through each setup; each selects its own record type.
- 1988's data files have no line breaks; the setups' `RECFM=F` and
  `LRECL` say how to split them.
- 2002's setups come in three files; pass them in the order input,
  variable labels, value labels.
- From 2006-2010 on, the value labels are in comments, which the
  default `commented_formats = TRUE` reads.

Respondent files have thousands of variables, so `col_select` is worth
using. `n_max = 0` returns every column's name and labels with no rows,
though it still scans the data. To check a read, compare `nrow()` with
the count in CDC's codebook, check `anyDuplicated(resp$CASEID)` is 0,
and look at `attr(resp, "warnings")`.
`?datparser_nsfg` has more. CDC's files are not part of this
repository, and nothing made from them may be committed to it.

## Troubleshooting

- **Many values are `NA`, or a warning says many records are shorter
  than a column.** The data file may not be the one the setup
  describes. Check the pair against the table in `?datparser_nsfg`, and
  for 1976 and 1982 that you used the setup for the record type you
  want. The warning gives only a count and a column;
  `readLines(file, n = 5)` shows the first lines, or
  `readBin(file, "raw", n)` the first `n` bytes of a file without line
  breaks.
- **A warning says values are not numbers.** The columns in `INPUT` are
  off, or the field holds text. The warning names the variable and the
  first record with such a value.
- **No value labels.** Check that the setup's `FORMAT` statement names
  the variable, and that `commented_formats` is `TRUE` if the formats
  are in a comment. For a 2002-style setup, pass every file.
- **Tagged NAs vanished.** `factors = TRUE` turns them into plain `NA`.
  Read with `factors = FALSE`, then
  `haven::as_factor(haven::labelled(x, attr(x, "labels")))` gives a
  factor with a level for each label text; tagged NAs with the same
  text share one. `haven::as_factor(x)` on the plain column ignores
  the labels.
- **Values became missing that should not have.** Look for `DO` in the
  warnings. The statements inside a `DO` block run on every record.
- **`attr(x, "label")` returns codes.** Without `exact = TRUE`, `attr()`
  matches `"labels"` when a column has value labels but no variable
  label. Use `attr(x, "label", exact = TRUE)`.
- **`recodes = "tagged"` stops.** A variable recodes more distinct codes
  to `.` than it has letters `.a` to `.z` free. Use `recodes = "setup"`.
- **"INPUT form not supported".** The setup uses pointer controls,
  informats or list input, which datparser does not read. Only column
  input (`X 10-12`) is supported.

Report a setup that reads wrongly at
<https://github.com/jbearak/datparser/issues>, with the setup lines
involved.

## Other packages

| | datparser | asciiSetupReader | SAScii | readr `read_fwf()` |
|---|---|---|---|---|
| Columns from a SAS setup | yes | yes (also SPSS) | yes | no; you give positions, or it guesses them |
| Variable labels | `label` attribute | column names, by default | no | no |
| Value labels | `labels` attribute, codes kept | replace the codes, by default | no | no |
| Missing-value recodes | `NA`, tagged NA, or kept | `NA`, or kept | no | `na` strings |
| Record-type selection | yes | no | no | no |
| `RECFM=F` (no line breaks) | yes | no | no | no |
| A setup in several files | yes | no | no | n/a |
| Long and wide benchmark above | 0.22 s, 0.17 s | 1.60 s, 3.88 s | not run | 0.16 s, 1.06 s (values only) |

The asciiSetupReader and SAScii cells were checked by running
asciiSetupReader 3.0.0 and SAScii 1.0.2 on small setups of each kind.
On a setup that selects a record type, asciiSetupReader returned every
record and only the selecting variable; SAScii stopped with an error on
that setup and on `RECFM=F`.
Use asciiSetupReader for SPSS setups, and readr when there is no setup.

Coming from asciiSetupReader's `read_ascii_setup()`, these arguments
roughly correspond:

| asciiSetupReader | datparser |
|---|---|
| `use_value_labels = TRUE` (default) | `factors = TRUE` |
| `use_value_labels = FALSE` | `factors = FALSE` (default) |
| `select_columns` | `col_select`, with the setup's names |
| `missing_values = "all"` (default) | `include_commented_recodes = TRUE` |
| `missing_values = "active"` | the default |
| `missing_values = "none"` | `recodes = "none"` (other `IF` statements still run) |
| `use_clean_names = TRUE` (default) | no equivalent: names stay the setup's, labels go in `attr(x, "label")` |

For a code the setup both labels and recodes to `.`,
such as `99 = 'Unknown'`, asciiSetupReader 3.0.0 returned the label
text `"Unknown"`, where datparser gives `NA`. To keep the label in a
factor, read with `recodes = "none", factors = TRUE`; to keep it on a
tagged NA, read with `recodes = "tagged"` and `factors = FALSE`.

## Tests and the oracle

Expected values come from open-source readers only. The oracle for
fixed-width reads is asciiSetupReader (MIT), with haven for tagged NAs
(`docs/adr/0005-oracles.md`). Three comparisons check the reader:

1. **A synthetic file.** A setup and data file in CDC's style are
   made from a fixed seed and read with asciiSetupReader; haven makes
   its codes into tagged NAs for `recodes = "tagged"`. The result is
   saved as JSON, and the R tests, which run in CI, compare
   `read_fixed_width()` with it.
2. **The NSFG against asciiSetupReader.** All 21 NSFG female
   respondent and pregnancy files are read with both packages, and the
   row counts, names, values, variable labels and value labels are
   compared.
3. **The NSFG against a `.dta` copy.** The same 21 reads are compared
   with dtaparser's `read_dta()` on `.dta` files that pandas writes
   from the same `.dat` files. For 2002 on, the layout and labels of
   those files come from CDC's Stata dictionaries and label programs
   (`.dct`, `.do`), a second description of each file by CDC. CDC
   published no Stata programs for 1973 to 1995, so for those cycles
   they come from the same SAS setups through a different parser.
   Stata itself is not run.

The two NSFG comparisons need CDC's files, which are not in this
repository, so they run on a local copy and not in CI. The files that
do each part:

- `compat/fixed_width/make_fixed_width.R` writes a synthetic setup and
  data file in CDC's style from a fixed seed.
  `compat/fixed_width/expected_fixed_width.R` reads them with
  asciiSetupReader, makes the tagged NAs with haven, and writes
  `compat/expected/fixed_width.json`. Run both from the repository root.
- `tests/testthat` checks the R package, including against that JSON
  file when run from a checkout.
- `rust-tests/` holds the Rust tests of `src/rust/fixed_width`:
  `cd rust-tests && cargo test`.
- `scripts/check-nsfg.R` runs the second comparison. It says where to
  get CDC's files.
- `tests/testthat/test-nsfg-cross-format.R` runs the third. The `.dta`
  files come from dta-parser's `bench/nsfg/make.py`. It compares rows, keys, values, missing positions
  and every value label. It ignores the case of column names and label
  text, and allows a difference only where CDC's programs or the
  `.dta` storage type explain it (single-precision storage, a code
  CDC's SAS and Stata programs label differently, or a value the SAS
  setup's data step changes, adds or reads as a record type). Variable
  labels are reported, not compared. It runs
  only when `NSFG_DIR`, `NSFG_SETUP_DIR`, `NSFG_STATA_DIR` and
  `NSFG_DTA_DIR` are set, against the dtaparser commit pinned in
  `tests/testthat/nsfg-counterpart.dcf`; the file says how. dta-parser
  runs the same file against a pinned datparser.

Run the R tests against an installed package with
`testthat::test_dir("tests/testthat", package = "datparser", load_package = "installed")`.

`docs/adr/` and `docs/plans/` hold the design records for the reader,
copied from dta-parser. `NEWS.md` lists the changes.

## Credits

The reader began as part of
[dta-parser](https://github.com/jbearak/dta-parser) and was moved here
with its tests. asciiSetupReader, by Jacob Kaplan, is the oracle for
its tests. haven's tagged NAs are the layout for `.a` to `.z`.

## License

GPL-3. See `LICENSE`.
