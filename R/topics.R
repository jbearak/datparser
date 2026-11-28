#' The SAS statements read_fixed_width() reads
#'
#' A SAS setup file is a SAS program. [read_fixed_width()] does not run
#' SAS; it reads the statements that describe a fixed-width file and
#' runs the few kinds of data-step code that survey setups use. This page
#' lists what it reads, what it skips (with a warning, unless the table
#' says otherwise) and what makes it stop with an error.
#'
#' @section Statements it reads:
#' | Statement | What the reader does with it |
#' |---|---|
#' | `DATA` | Starts the data step. `INPUT`, `IF` and assignments count only inside one. |
#' | `INPUT name [$] start[-end] ...` | Defines each variable and its columns (from 1). `$` makes a string. Columns may overlap. A trailing `@` is allowed. |
#' | `INFILE ... LRECL=n RECFM=F` | `RECFM=F` or `FB` with `LRECL=n`: the file is records of `n` bytes with no line breaks. Without `RECFM=F`, records are lines (LF or CRLF) and `LRECL=n` cuts each line at `n` bytes. The file name and other options are ignored; the data come from `file`. |
#' | `IF cond THEN DELETE;` | Drops the records `cond` holds for, before `skip` and `n_max` count. May be followed by `ELSE INPUT ...;`, which defines more variables, as in `INPUT rec_type 1 @; IF rec_type < 5 THEN DELETE; ELSE INPUT ...;`. |
#' | `IF cond THEN X = value;` | Sets `X` to a number, a quoted string, `.` or `.A` to `.Z` where `cond` holds. One that sets a variable to missing when it equals one of a few numbers is a missing-value recode, which `recodes` controls ([datparser_missing]); every other one always runs. |
#' | `X = INPUT(S, w.);` | Makes a numeric variable `X` from the first `w` characters of the string variable `S`. |
#' | `LABEL X = 'text' ...;` | Sets variable labels. The `=` may be left out. |
#' | `PROC FORMAT; VALUE name code = 'text' ...;` | Defines value labels for whole numbers from -2,147,483,647 to 2,147,483,620 and for `.A` to `.Z`. Options in parentheses after the name, such as `(MULTILABEL)`, are ignored. |
#' | `FORMAT X Y name. ...;` | Gives `X` and `Y` the value labels of `VALUE name`. SAS formats such as `8.2` and formats no `VALUE` defines add no labels. |
#' | `RUN`, `QUIT`, `LIBNAME`, `OPTIONS`, `TITLE`, `FILENAME` | Ignored, without a warning. |
#' | `LENGTH X 8;` | Ignored, without a warning, for numbers: it sets only how SAS stores them. A string's `LENGTH` (`LENGTH S $ 5`) is skipped with a warning. |
#'
#' A condition compares an `INPUT` variable with a number, a quoted
#' string or a missing value, using `=`, `^=`, `~=`, `<`, `<=`, `>`,
#' `>=` or `EQ`, `NE`, `LT`, `LE`, `GT`, `GE`, and combines comparisons
#' with `AND` (`&`), `OR` (`|`) and parentheses. SAS's order holds:
#' missing values are below every number.
#'
#' Keywords and variable names are case-insensitive; columns keep the
#' case `INPUT` gives them. Comments (`/* ... */` and `* ... ;`) are
#' dropped, except that a block comment holding only a `PROC FORMAT`
#' step or a `FORMAT` statement is read as code (see `commented_formats`
#' in [read_fixed_width()]) and, if you ask, comments holding only
#' missing-value recodes are too ([datparser_missing]).
#'
#' A setup may be split across files: give `setup` their paths in order.
#'
#' @section What it skips with a warning:
#' - Other procedures (`PROC SORT`, `PROC MEANS`, ...) and their
#'   statements.
#' - In `VALUE`: ranges (`1-5`), `OTHER`, `LOW`, `HIGH`, keys that are
#'   not whole numbers, and character formats (`VALUE $name`).
#' - `IF` statements of other forms, such as `IN` lists, `DO` blocks, or
#'   an action other than `DELETE` or setting one variable to a
#'   constant.
#' - Assignments other than `X = INPUT(S, w.)`, such as `X = Y * 2`.
#' - `LABEL`, `FORMAT` or `IF` naming a variable that no `INPUT` defines.
#' - Any other statement in the data step, such as `DROP`, `KEEP`,
#'   `ARRAY` or `OUTPUT`.
#'
#' Each skipped statement is one line of the warning described in
#' [datparser_conditions].
#'
#' @section What stops it:
#' The reader stops with an error, naming the setup file and line, when
#' the setup:
#' - has no `INPUT` statement;
#' - uses an `INPUT` form other than column input, such as pointer
#'   controls (`@10 X 2.`), informats (`X 8.2`) or list input (`X $`);
#' - reads the same name as a string and as a number;
#' - has a quoted string that is not closed, or a `LABEL` or `VALUE`
#'   whose text is not a quoted string;
#' - has `RECFM=F` without `LRECL`, or a data file whose size is not a
#'   whole number of such records;
#' - sets a number to text, or a string to a number;
#' - uses `INPUT()` on a numeric variable, or to make a variable `INPUT`
#'   already defines;
#' - runs statements in an order whose result the reader cannot give
#'   (a condition that reads a variable an earlier statement assigned).
#'
#' @section Values and text:
#' A field's leading and trailing blanks are dropped. A numeric field
#' that is blank or `.` is missing. A numeric field may have a sign, a
#' decimal point and an exponent; any other text is read as missing,
#' with a warning that counts such fields. Columns past the end of a
#' short record are blank.
#'
#' The setup and the data are each read as UTF-8 when the whole file is
#' valid UTF-8, and as Windows-1252 otherwise.
#'
#' @seealso [read_fixed_width()], [datparser_missing], [datparser_conditions]
#' @name datparser_setup
#' @aliases datparser-setup
NULL

#' Missing values in read_fixed_width()
#'
#' Survey setups mark missing answers in two ways. Most use codes such as
#' 98 (don't know) or 99 (not ascertained) in the data, with statements
#' like `IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;` that recode them.
#' Some recode to SAS's special missing values `.A` to `.Z` instead.
#' [read_fixed_width()]'s `recodes` argument says what to do with these
#' statements.
#'
#' @section What counts as a recode:
#' A recode is `IF cond THEN X = .;` (or `.A` to `.Z`) where `cond` is
#' one or more tests `X = number` joined by `OR`, all on the variable it
#' sets, as in `IF (X = 97 OR X = 98 OR X = 99) THEN X = .;`. Other
#' statements that set a variable to missing, such as
#' `IF X >= 97 THEN X = .;` or `IF Y = 1 THEN X = .;`, are not recodes:
#' they run under every `recodes` mode and leave the value labels as
#' they are.
#'
#' @section The three modes:
#' - `recodes = "setup"` (the default) runs the recodes as SAS would. A
#'   code recoded to `.` becomes `NA`, and its value label is dropped. A
#'   code recoded to `.A` to `.Z` becomes a tagged NA (below), and its
#'   label moves to that tagged NA. Codes recoded to the same letter share
#'   one label, their texts joined by `" / "`.
#' - `recodes = "tagged"` keeps why each value is missing. For each
#'   variable, the codes recoded to `.` become the tagged NAs `.a`,
#'   `.b`, ... in the order the setup names them, and each code's value
#'   label moves to its letter. Letters the setup itself assigns to that
#'   variable are not reused. If a variable recodes more codes than it
#'   has letters free, the read stops with an error; use `"setup"` for
#'   that file.
#' - `recodes = "none"` ignores the recodes, so the codes stay numbers
#'   with their labels.
#'
#' A letter means what that variable's labels say: `.a` is the first
#' code recoded for that variable, so it can stand for "Don't know" in
#' one column and "Refused" in another.
#'
#' @section Tagged NAs:
#' A tagged NA is haven's way of storing `.a` to `.z` in a double: it is
#' `NA` to R (`is.na()` is `TRUE`), and [haven::na_tag()] returns its
#' letter. A column holding one is a double, so it can be a double in one
#' read and an integer in another, depending on `skip` and `n_max`. The
#' `labels` attribute holds tagged NAs too, named by their text.
#' `haven::labelled(x, attr(x, "labels"))` makes a column into haven's
#' class, and `haven::as_factor()` can then use the labels.
#'
#' With `factors = TRUE`, a factor cannot hold tagged NAs, so they become
#' plain `NA`, with a warning of class `datparser_extended_missing` unless
#' `warn_extended_missing = FALSE`.
#'
#' @section Recodes the setup has commented out:
#' Some setups leave the recodes in a comment for the user to turn on:
#' ```
#' /*
#' IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;
#' */
#' ```
#' These stay comments unless `include_commented_recodes = TRUE`, which
#' runs them as if they were code; `recodes` still says what they become.
#' A comment supplies recodes only if it is a block comment between
#' statements or a `* ... ;` comment statement, comes after the data
#' step's `INPUT`, and holds nothing but rules that set a variable to
#' missing. A comment that also holds prose, `DO`, `ELSE` or other SAS
#' stays a comment, with a warning if it held such a rule. Among those
#' rules, only recodes (above) are read; others are skipped with a
#' warning. A code that a live recode of the same variable names keeps
#' the live recode. A commented rule never makes a read fail: one that
#' the setup's order of statements, or the letters `.a` to `.z` under
#' `"tagged"`, cannot take is skipped with a warning.
#'
#' @examples
#' dir <- tempfile()
#' dir.create(dir)
#' writeLines(c(
#'   "PROC FORMAT; VALUE kidsf 0='None' 98='DK' 99='Not ascertained';",
#'   "DATA; INPUT ID 1-3 KIDS 4-5;",
#'   "IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;",
#'   "FORMAT KIDS kidsf.;"
#' ), file.path(dir, "survey.sas"))
#' writeLines(c("001 2", "00298", "00399", "004 0"), file.path(dir, "survey.dat"))
#' read <- function(...) {
#'   read_fixed_width(file.path(dir, "survey.dat"), file.path(dir, "survey.sas"), ...)$KIDS
#' }
#'
#' read()                      # 98 and 99 are NA
#' read(recodes = "none")      # the codes stay numbers
#' kids <- read(recodes = "tagged")
#' is.na(kids)
#' if (requireNamespace("haven", quietly = TRUE)) haven::na_tag(kids)   # NA "a" "b" NA
#' attr(kids, "labels")
#' @seealso [read_fixed_width()], [datparser_setup]
#' @name datparser_missing
#' @aliases datparser-missing
NULL

#' Warnings and errors from read_fixed_width()
#'
#' [read_fixed_width()] reads what it can and says what it skipped. This
#' page lists what it warns about, how to see every message, and how to
#' catch or silence them.
#'
#' @section The setup warning:
#' After a read, one warning of class `datparser_fixed_width_warning`
#' shows the first eight messages, and the tibble's `warnings` attribute
#' holds them all, so `attr(df, "warnings")` lists everything the reader
#' skipped or changed. The messages are about:
#' - statements skipped (see [datparser_setup] for which);
#' - value labels skipped, such as ranges or `OTHER` in `VALUE`;
#' - a value label with stray quotes, such as `2 = ""DAY AFTER" PILL"`,
#'   read from its first quote to the last on its line (these come
#'   first);
#' - `LABEL`, `FORMAT` or `IF` naming a variable no `INPUT` defines;
#' - `INPUT` reading a name twice (it keeps the first position and the
#'   last columns' values);
#' - numeric fields that are not numbers, read as `NA`, with how many
#'   and the first record;
#' - records shorter than the last column `INPUT` reads, which often
#'   means the data file is not the one the setup describes;
#' - no record kept.
#'
#' A variable label with stray quotes, such as
#' `X = "WHETHER " SAME AS LAST MONTH" WAS ANSWERED"`, is read from its
#' first quote to its last without a warning.
#'
#' The warning also has class `datakit_fixed_width_warning`, its class
#' before datparser.
#'
#' @section Extended missing values in factors:
#' With `factors = TRUE`, tagged NAs become plain `NA` in a factor, with
#' a warning of class `datparser_extended_missing` (also
#' `dtaparser_extended_missing`) naming the columns. Set
#' `warn_extended_missing = FALSE` to silence only this one.
#'
#' @section Errors:
#' Errors are plain R errors (class `simpleError`), raised before any
#' data are returned. One from the setup names its file and line, such
#' as `setup line 12: ...`, or `setup file 2 line 8: ...` when `setup`
#' has several files. [datparser_setup] lists what stops a read.
#' `recodes = "tagged"` also stops when a variable recodes more codes than
#' there are letters `.a` to `.z` left.
#'
#' @examples
#' dir <- tempfile()
#' dir.create(dir)
#' writeLines(c(
#'   "DATA; INPUT ID 1-3 KIDS 4-5;",
#'   "IF KIDS IN (98, 99) THEN KIDS = .;",
#'   "KEEP ID KIDS;"
#' ), file.path(dir, "survey.sas"))
#' writeLines(c("001 2", "00298"), file.path(dir, "survey.dat"))
#' dat <- file.path(dir, "survey.dat")
#' sas <- file.path(dir, "survey.sas")
#'
#' # See every message.
#' df <- suppressWarnings(read_fixed_width(dat, sas))
#' attr(df, "warnings")
#'
#' # Silence only the setup warning.
#' df <- withCallingHandlers(
#'   read_fixed_width(dat, sas),
#'   datparser_fixed_width_warning = function(w) invokeRestart("muffleWarning")
#' )
#'
#' # Catch an error.
#' writeLines("DATA; INPUT ID 1-3 KIDS 4-5 @10 AGE 2.;", sas)
#' tryCatch(read_fixed_width(dat, sas), error = function(e) conditionMessage(e))
#' @seealso [read_fixed_width()], [datparser_setup]
#' @name datparser_conditions
#' @aliases datparser-conditions datparser_fixed_width_warning datparser_extended_missing
NULL

#' Reading the National Survey of Family Growth
#'
#' CDC publishes each NSFG cycle from 1973 to 2017-2019 as fixed-width
#' `.dat` files with SAS setup files, and [read_fixed_width()] reads all
#' the female respondent and pregnancy files. CDC's files are not part of
#' datparser; download them yourself and keep them under CDC's terms.
#'
#' @section Getting the files:
#' The setup files are at
#' <https://ftp.cdc.gov/pub/Health_Statistics/NCHS/Datasets/NSFG/sas/>,
#' and the data files are one directory up, at
#' <https://ftp.cdc.gov/pub/Health_Statistics/NCHS/Datasets/NSFG/>.
#' A cycle's setup and data file share a stem: for 2017-2019,
#' `2017_2019_FemRespSetup.sas` describes `2017_2019_FemRespData.dat`.
#'
#' ```
#' library(datparser)
#' resp <- read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas")
#' preg <- read_fixed_width("2017_2019_FemPregData.dat", "2017_2019_FemPregSetup.sas")
#' ```
#'
#' @section What differs by cycle:
#' - **1976 and 1982.** One data file holds respondent and pregnancy
#'   records. Each setup selects its own record type
#'   (`INPUT rec_type 1 @; IF ... THEN DELETE; ELSE INPUT ...`), so read
#'   the same `.dat` file through each setup.
#' - **1988.** The data files have no line breaks; the setups say so
#'   with `RECFM=F` and `LRECL`, and the reader splits the records.
#' - **2002.** Each setup comes in three files: input, variable labels
#'   and value labels. Pass all three, in that order:
#'   `setup = c("2002FemRespInput.sas", "2002FemRespVarLabel.sas",
#'   "2002FemRespValueLabel.sas")`.
#' - **2006-2010 on.** The `PROC FORMAT` step and `FORMAT` statement are
#'   inside block comments. `commented_formats = TRUE`, the default,
#'   reads them, so the value labels are there.
#'
#' @section Wide files:
#' Respondent files have thousands of variables. `col_select` reads only
#' the ones you name, which is faster and warns only about them:
#' ```
#' read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas",
#'                  col_select = c(CASEID, tidyselect::starts_with("AGE")))
#' ```
#' Use `n_max = 0` to read every variable's name and labels without its
#' values.
#'
#' @section Keeping why a value is missing:
#' The setups recode answers such as "don't know" and "refused" to `.`.
#' `recodes = "tagged"` keeps them apart as tagged NAs, each with its
#' label, and `recodes = "none"` keeps the codes as numbers
#' ([datparser_missing]).
#'
#' @section Checks:
#' `scripts/check-nsfg.R` in the GitHub repository compares
#' `read_fixed_width()` with asciiSetupReader on all 21 files, and
#' `tests/testthat/test-nsfg-cross-format.R` compares it with dtaparser's
#' reading of `.dat` files converted to Stata format. Both need CDC's
#' files and run only on a local copy.
#'
#' @seealso [read_fixed_width()], [datparser_missing]
#' @name datparser_nsfg
#' @aliases datparser-nsfg nsfg
NULL
