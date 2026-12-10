#' datparser: read fixed-width text files through their SAS setup files
#'
#' Many public surveys come as a fixed-width text file (`.dat`) and a SAS
#' program (`.sas`, the "setup") that says which columns hold which
#' variable, what each variable and value means, and which codes are
#' missing. datparser reads the two together with one function,
#' [read_fixed_width()], and returns a tibble with labels attached. It
#' was written for CDC's National Survey of Family Growth (NSFG) and is
#' checked against every female respondent and pregnancy file from 1973
#' to 2017-2019 (see "How it is tested" below).
#'
#' @section Start here:
#' `example(read_fixed_width)` writes a small setup and data file, reads
#' them and prints the result. With your own files:
#' ```
#' df <- read_fixed_width("survey.dat", "survey.sas")
#' attr(df$KIDS, "label", exact = TRUE)   # a variable label
#' attr(df$KIDS, "labels")                 # value labels: codes named by their text
#' attr(df, "warnings")                    # what the reader skipped, or NULL
#' ```
#' Write `exact = TRUE` when asking for `"label"`. Without it, `attr()`
#' returns the `"labels"` attribute for a column that has value labels
#' but no variable label.
#'
#' @section Help topics:
#' - [read_fixed_width()]: the function, its arguments and what it
#'   returns.
#' - [datparser_setup]: which SAS statements the reader runs, which it
#'   skips, and which stop it.
#' - [datparser_missing]: missing values, the three `recodes` modes,
#'   tagged NAs, and recodes that a setup has commented out.
#' - [datparser_conditions]: the warnings and errors, and how to inspect,
#'   catch or silence them.
#' - [datparser_nsfg]: reading the NSFG from CDC's files, cycle by
#'   cycle.
#'
#' `news(package = "datparser")` lists the changes in each version.
#'
#' @section Troubleshooting:
#' - *A warning says many records are shorter than a column.* The data
#'   file may not be the one the setup describes, or its lines may have
#'   lost trailing blanks. The warning gives the count and the column;
#'   `readLines(file, n = 5)` shows the first lines (for `RECFM=F` files,
#'   which have no line breaks, `readBin(file, "raw", n)` gives the
#'   first `n` bytes).
#' - *A warning says values are not numbers.* It names the variable and
#'   the first record with such a value. Check that the setup and data
#'   file are a pair, then look at that record's columns.
#' - *No value labels.* Check that a `FORMAT` statement gives the
#'   variable a format that a `VALUE` statement defines, and that
#'   `commented_formats = TRUE` if they are in a comment. Pass every file
#'   of a setup split across several.
#' - *Tagged NAs became plain `NA`.* `factors = TRUE` does that. Read with
#'   `factors = FALSE`; then
#'   `haven::as_factor(haven::labelled(x, attr(x, "labels")))` gives a
#'   factor with a level for each label text ([datparser_missing] has the
#'   details). `haven::as_factor(x)` on the plain column ignores the
#'   labels.
#' - *Values became missing under a `DO` block.* The reader skips
#'   `IF ... THEN DO;` but runs the statements inside it on every record;
#'   see [datparser_setup].
#' - *`recodes = "tagged"` stops.* A variable recodes more codes to `.`
#'   than it has letters `.a` to `.z` free. Use `recodes = "setup"`.
#' - *"INPUT form not supported".* Only column input (`X 10-12`) is read,
#'   not pointer controls, informats or list input.
#'
#' @section Speed and memory:
#' `scripts/bench-fixed-width.R` in the GitHub repository times two
#' synthetic files on an Apple M-series Mac (best of three runs):
#'
#' | Reader | Work done | Long | Wide |
#' |---|---|---|---|
#' | datparser | setup, values, labels, recodes | 0.22 s | 0.17 s |
#' | datparser, 5 columns | setup, values, labels, recodes | 0.06 s | 0.02 s |
#' | asciiSetupReader 3.0.0 | setup, values, labels, recodes | 1.60 s | 3.88 s |
#' | readr `read_fwf()` | values only | 0.16 s | 1.06 s |
#'
#' The long file is 1,000,000 records of 31 columns (63 MB); the wide one
#' is 10,000 records of 3,000 columns (60 MB). datparser and
#' asciiSetupReader read the column positions from the setup and also
#' apply its labels and recodes. readr does not read the setup: the
#' script supplied the column positions before timing `read_fwf()`, and
#' it returns only the values, so its row is a baseline for parsing the
#' text alone.
#'
#' The reader holds in memory the whole data file, an index of its
#' records (24 bytes each), the text of every kept record for each string
#' column selected, and the columns it returns. `col_select` cuts both
#' the scan and the columns. `skip` and `n_max` cut only the columns
#' returned. Every kept record is still scanned. A read that would take
#' far more work or memory than the files' sizes call for stops with an
#' error (see "What stops it" in [datparser_setup]). On the files above, a
#' full read peaked at 288 MB and 255 MB above R's own use, `n_max = 0`
#' at 147 MB and 89 MB, and five columns at 133 MB and 87 MB.
#'
#' Large files are read on several threads, by default at most three (on
#' x86, half the processor count, up to three). Small scans use one. The
#' environment variable `DTA_THREADS`, named for the dta-parser project
#' the reader comes from, sets the most it may use, up to the processor
#' count: `Sys.setenv(DTA_THREADS = 1)` uses one.
#'
#' @section How it is tested:
#' Expected values come from other open-source readers: asciiSetupReader
#' for values and labels, and haven for tagged NAs. The package's tests
#' compare `read_fixed_width()` with what asciiSetupReader and haven gave
#' on a synthetic setup in CDC's style. Outside the package, scripts in
#' the GitHub repository compare it with asciiSetupReader on all 21 NSFG
#' female respondent and pregnancy files, and with dtaparser on `.dta`
#' files that pandas writes from them, with the layout and labels of
#' CDC's Stata dictionaries and label programs (`.dct`, `.do`) for 2002
#' on and of the SAS setups before that. Stata itself is not run. Both
#' need CDC's files; [datparser_nsfg] has the details.
#'
#' @section Other packages:
#' asciiSetupReader also reads text data through SAS (and SPSS) setup
#' files. By default it replaces codes with their value labels and names
#' columns by their variable labels; datparser keeps the codes and the
#' setup's names, and puts both kinds of label in attributes.
#' asciiSetupReader does not run record-type selection, `RECFM=F` records
#' or a setup split across files, which some NSFG cycles need. SAScii
#' reads the `INPUT` columns of a setup but not its labels or recodes.
#' readr's `read_fwf()` reads fixed-width files from column positions you
#' give it, or that it guesses from blank columns, with no setup file. [haven::labelled()] and [haven::na_tag()]
#' work on the columns datparser returns.
#'
#' Coming from asciiSetupReader's `read_ascii_setup()`, these arguments
#' roughly correspond:
#' - `use_value_labels = TRUE` (its default): `factors = TRUE` gives the
#'   label text, as factor levels. For a code that the setup both labels
#'   and recodes to `.`, such as `99 = 'Unknown'`, asciiSetupReader 3.0.0
#'   returned the label text `"Unknown"`, where datparser gives `NA`.
#'   To keep the label in a factor, use `recodes = "none"` with
#'   `factors = TRUE` (the code stays a level); to keep it as a tagged NA,
#'   use `recodes = "tagged"` with `factors = FALSE`.
#' - `select_columns`: `col_select`, which takes the setup's names.
#' - `missing_values = "active"`: the default. `"all"`: also set
#'   `include_commented_recodes = TRUE`. `"none"`: `recodes = "none"`
#'   (the setup's other `IF` statements still run).
#' - `use_clean_names = TRUE` (its default) names columns by their
#'   labels; datparser keeps the setup's names and puts the label in
#'   `attr(x, "label")`.
#'
#' @aliases datparser
"_PACKAGE"
