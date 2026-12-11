#' The SAS statements read_fixed_width() reads
#'
#' A SAS setup file is a SAS program. [read_fixed_width()] does not run
#' SAS; it reads the statements that describe a fixed-width file and
#' runs the few kinds of data-step code that survey setups use. This page
#' lists what it reads, what it skips (with a warning, unless the table
#' says otherwise) and what makes it stop with an error.
#'
#' @section Statements it reads:
#' \describe{
#' \item{`DATA`}{Starts the data step. `INPUT`, `IF` and assignments count only inside one. The step lasts until the next `PROC` or `DATA`; `RUN` does not end it, and neither does a commented `PROC FORMAT` step read as code. Every DATA step is read into one data set: a `DATA` statement after an `INPUT` gets a warning, as SAS would make a second data set. Data set options, such as `DATA x(KEEP=A);`, are ignored with a warning.}
#' \item{`INPUT name [$] start[-end] ...`}{Defines each variable and its columns, counted in bytes from 1. `$` makes a string. Columns may overlap: one variable's columns may lie inside another's, as a recode over its parts does, but two ranges that run into each other, such as 1-4 and 4-7, get a warning. A trailing `@` is allowed. Every `INPUT` reads the same record: one that follows an `INPUT` without a trailing `@`, where SAS would read the next record, gets a warning. A name read twice keeps its first position and the last columns given, with a warning.}
#' \item{`INFILE ... LRECL=n RECFM=F`}{`RECFM=F` or `RECFM=FB` with `LRECL=n`: the file is records of `n` bytes with no line breaks. With any other `RECFM`, or none, records are lines (LF or CRLF, or CR in a file with no LF) and `LRECL=n` cuts each line at `n` bytes. The file name and other options are ignored; the data come from `file`. `FIRSTOBS`, `OBS`, `DLM`, `DLMSTR`, `DELIMITER` and `DSD`, which would change the records or fields read, are ignored with a warning: every record is read, by column. So are `LINESIZE` (or `LS`), as every byte of a record is read, and `ENCODING`, as the data are read as described below. `MISSOVER`, `TRUNCOVER`, `PAD`, `END=` and other options that change nothing read are ignored without a warning; any other option, such as `STOPOVER`, is ignored with one, as is a `RECFM` other than `F`, `FB`, `V`, `VB` or `D`. `FILEVAR=` and `RECFM=N` are errors, as is an `INFILE` that names a list of files, `INFILE ('a.dat' 'b.dat')` or `INFILE '("a.dat" "b.dat")'`, or by a wildcard, `INFILE 'dir/*.dat'`, or a fileref that `FILENAME` gives one: one data file is read, by record.}
#' \item{`IF cond THEN DELETE;`}{Drops the records `cond` holds for, before `skip` and `n_max` count. May be followed by `ELSE INPUT ...;`, which defines more variables, as in `INPUT rec_type 1 @; IF rec_type < 5 THEN DELETE; ELSE INPUT ...;`.}
#' \item{`IF cond THEN X = value;`}{Sets `X` to a number, a quoted string, `.` or `.A` to `.Z` where `cond` holds. A string may be set only to a quoted string. One that sets a variable to missing when it equals one of a few numbers is a missing-value recode, which `recodes` controls ([datparser_missing]); every other one runs under every `recodes` mode, if the order rules below allow it.}
#' \item{`X = INPUT(S, w.);`}{Makes a numeric variable `X` from the first `w` bytes of the string variable `S`. `w` is 1 to 32.}
#' \item{`LABEL X = 'text' ...;`}{Sets variable labels. The `=` may be left out.}
#' \item{`PROC FORMAT; VALUE name code = 'text' ...;`}{Defines value labels for whole numbers as written (`1.0` and `1e2` are; `0.99999999999999999`, though a double rounds it to 1, is not) from -2,147,483,647 to 2,147,483,620 and for `.A` to `.Z`. Options in parentheses after the name: with `MULTILABEL`, a value given two labels keeps the first, which SAS shows; without it, the last. `NOTSORTED`, `DEFAULT=`, `MIN=` and `MAX=` are ignored, and any other option, such as `FUZZ=`, is ignored with a warning, as only a value equal to a key gets its label. A list with no `)` before the first label is an error. `PROC FORMAT CNTLIN=` is ignored with a warning: the formats it would read from a data set add no labels.}
#' \item{`FORMAT X Y name. ...;`}{Gives `X` and `Y` the value labels of `VALUE name`. A width after the name, as in `name8.` or `name8.2`, is allowed. SAS formats such as `8.2` and `$20.`, and formats no `VALUE` defines, add no labels. The last `FORMAT` to name a variable decides, as in SAS: a later SAS format, or the name with no format (`FORMAT X;`), takes the labels away. `_ALL_`, `_NUMERIC_` and `_CHARACTER_` stand for every variable, every numeric one and every string one, so `FORMAT _ALL_;` takes every variable's labels away.}
#' \item{`RUN`, `QUIT`}{End a `PROC` step, without a warning. They do not end the data step. `RUN CANCEL;` is read as `RUN;`, with a warning: the step is still read.}
#' \item{`LIBNAME`, `OPTIONS`, `TITLE`, `FILENAME`}{Ignored, without a warning; a `FILENAME` with `RECFM` or `LRECL` gets a warning, as records are read as `INFILE` gives them, and so does `OPTIONS LRECL=` when no `INFILE` gives `LRECL`. A `FILENAME` that gives a list of files, `FILENAME f ('a.dat' 'b.dat')`, `FILENAME f '("a.dat" "b.dat")'` or `FILENAME f 'dir/*.dat'`, is an error when an `INFILE` names it.}
#' \item{`LENGTH X 8;`}{Ignored, without a warning, for numbers: it sets only how SAS stores them. A value that needs more bytes than it gives, which SAS would store less precisely, is warned about. A list such as `LENGTH X1-X3 3;` gives its length only to the names written, with a warning. A string's `LENGTH` (`LENGTH S $ 5`) is skipped with a warning. A numeric `LENGTH` naming a variable that a later `INPUT` reads as a string is an error.}
#' }
#'
#' A condition compares an `INPUT` variable with a number, a quoted
#' string or a missing value, using `=`, `^=`, `~=`, `<`, `<=`, `>`,
#' `>=` or `EQ`, `NE`, `LT`, `LE`, `GT`, `GE`, or tests it against a list
#' (`X IN (98, 99)`, `S IN ('a' 'b')`, the same as `X = 98 OR X = 99`),
#' and combines them with `AND` (`&`), `OR` (`|`) and parentheses.
#' SAS's order holds:
#' missing values are below every number.
#'
#' Keywords and variable names are case-insensitive; columns keep the
#' case `INPUT` gives them. Comments (`/* ... */` and `* ... ;`) are
#' dropped, except that a block comment holding only a `PROC FORMAT`
#' step or a `FORMAT` statement is read as code (see `commented_formats`
#' in [read_fixed_width()]) and, if you ask, comments holding only
#' missing-value recodes are too ([datparser_missing]).
#'
#' A setup may be split across files. Give `setup` their paths in order.
#'
#' @section What it skips with a warning:
#' - Other procedures (`PROC SORT`, `PROC MEANS`, ...) and their
#'   statements.
#' - In `VALUE`: ranges (`1-5`), `OTHER`, `LOW`, `HIGH` and keys that
#'   are not whole numbers, each with its own warning, and character
#'   formats (`VALUE $name`). A `FORMAT` that names a character format
#'   adds no labels, without a warning.
#' - `IF` statements of other forms, such as `NOT IN`, a list with a
#'   range (`IN (1:5)`) or with a signed number not set off by a comma
#'   (`IN (1 -2)`), or an action other than `DELETE` or setting one
#'   variable to a constant, or a condition with parentheses nested more
#'   than 64 deep.
#' - `IF cond THEN DO;` and `END;`. **The statements between them are not
#'   skipped**: the reader reads each on its own, so an `IF` inside the
#'   block runs on every record, without the block's condition. For
#'   `IF A = 1 THEN DO; IF B = 9 THEN B = .; END;`, every `B` of 9
#'   becomes missing, whatever `A` is. Check the warnings for `DO` and,
#'   if this matters, read with `recodes = "none"` or rewrite the setup
#'   as one `IF A = 1 AND B = 9 THEN B = .;`. That form is not a recode
#'   (it tests two variables), so it runs under every `recodes` mode and
#'   gives a plain `NA`, never a tagged one.
#' - Assignments other than `X = INPUT(S, w.)`, such as `X = Y * 2`.
#' - `LABEL`, `FORMAT` or `IF` naming a variable that neither `INPUT` nor
#'   `X = INPUT(S, w.)` defines.
#' - Any other statement in the data step, such as `DROP`, `KEEP`,
#'   `ARRAY` or `OUTPUT`.
#'
#' Each of these adds a message to the warning described in
#' [datparser_conditions]; an `IF` that names an unknown variable adds
#' two.
#'
#' @section What stops it:
#' The reader stops with an error when the setup:
#' - has no `INPUT` statement;
#' - uses an `INPUT` form other than column input, such as pointer
#'   controls (`@10 X 2.`), informats (`X 8.2`) or list input (`X $`);
#' - reads the same name as a string and as a number;
#' - has a quoted string or a `/*` comment that is not closed, or a
#'   `LABEL` or `VALUE` whose text is not a quoted string;
#' - has a name longer than 32 characters, the most SAS allows;
#' - has `RECFM=F` or `FB` without `LRECL`, an `LRECL` that is not a
#'   positive whole number, or a data file whose size is not a whole
#'   number of `RECFM=F` records;
#' - has inline data (`DATALINES`, `CARDS`, `LINES` or their `4` forms)
#'   in the DATA step, whose lines are data, not statements;
#' - has a macro definition (`%MACRO`), whose statements SAS runs only
#'   where the macro is called;
#' - has a second `INFILE` whose records differ from the first's:
#'   fixed-length (`RECFM=F` or `FB`) rather than lines, or another
#'   `LRECL` (one data file is read, with one record layout);
#' - has an `INFILE` with `FILEVAR=`, which reads the files a variable
#'   names;
#' - has a `VALUE` whose options in parentheses have no closing `)`
#'   before its first label;
#' - has a data file whose records need more memory than there is;
#' - compares or assigns text with a character that Windows-1252 has
#'   not, when the data file is Windows-1252 (a commented recode with
#'   such text is skipped with a warning);
#' - has an `INPUT` column or an `LRECL` past 4,294,967,295;
#' - sets a number to text, or a string to a number or a missing value
#'   (a commented recode that does is skipped with a warning);
#' - gives a numeric `LENGTH` to a variable a later `INPUT` reads as a
#'   string;
#' - has an `INPUT(S, w.)` width outside 1 to 32;
#' - uses `INPUT()` on a numeric variable, or to make a variable `INPUT`
#'   already defines, or `INPUT` reads a variable that `INPUT()` made;
#' - runs statements in an order whose result the reader cannot give.
#'   The reader runs each variable's statements in setup order, so a
#'   condition may not read a variable that an earlier statement
#'   assigned (its own target aside) or that `INPUT()` made; a variable
#'   that `INPUT()` reads may not be assigned after it; and an
#'   `IF ... THEN DELETE` condition may not read any assigned or made
#'   variable.
#'
#' Most of these errors name the setup line, and the file when there are
#' several. A setup with no `INPUT`, a `DELETE` order error and a data
#' file of partial `RECFM=F` records do not.
#'
#' The reader also stops, before it reads any values, when a read would
#' take far more work or memory than the files' sizes call for, as a
#' crafted setup can make it:
#' - when reading the columns selected from the records kept would take
#'   more than 32 units of work for each byte of the data file (and at
#'   least 2^28). Each value counts 8 for a number, the bytes R stores it
#'   in, or 32 and its text for a string; each byte its field holds, and
#'   each comparison its `IF` statements make (with the bytes of the
#'   field it reads), count too, as does each comparison of record
#'   selection on each record. Every variable has a value in every
#'   record, blank past the record's end, so a few megabytes of empty
#'   lines read through thousands of variables would otherwise fill
#'   memory. A setup whose variables each read their own columns costs
#'   about nine for each byte;
#' - when the columns selected would carry more value labels than four
#'   bytes for each byte of the setup (and at least 64 MiB), counting
#'   each label's text and 16 bytes, once for each column that has it.
#'
#' Selecting fewer columns with `col_select` makes either read possible.
#'
#' @section Values and text:
#' A field's leading and trailing blanks are dropped. A numeric field
#' that is blank or `.` is missing. A numeric field may have a sign, a
#' decimal point and an exponent; any other text is read as missing,
#' with a warning that counts such fields. Columns past the end of a
#' short record are blank; a field cut short by the record's end keeps
#' the part that is there. A string field that is a lone `.` is kept as
#' `.`, as asciiSetupReader keeps it, though SAS's column input reads it
#' as blank; when an `IF` compares that variable with a text for which
#' `.` and blank differ, such as `S = ' '`, a warning counts such fields.
#'
#' Columns and `INPUT()` widths count bytes, not characters. In a UTF-8
#' file, a column boundary inside a multi-byte character gives a string
#' column a replacement character (`U+FFFD`), with a warning that counts
#' such fields. A numeric field that is
#' not a number is read as missing, and an `IF` may then give it a value;
#' the warning counts the field either way.
#'
#' A UTF-8 byte order mark at the start of the setup or the data is not
#' part of either. A NUL byte in a string field ends the string in R,
#' with a warning that counts such fields.
#'
#' The setup and the data are each read as UTF-8 when the whole file is
#' valid UTF-8, and as Windows-1252 otherwise. The text that conditions
#' compare and assignments give is taken in the data file's encoding, so
#' `IF S = 'é' ...` matches a field holding `é` either way. A file that
#' is mostly UTF-8 with a few other bytes is read as Windows-1252 whole,
#' so its UTF-8 characters read as two or three others and no longer
#' match; such a file gets a warning naming the line of the first. In a
#' Windows-1252 data file, text with a character Windows-1252 has not,
#' such as a Chinese character, is an error.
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
#' A recode is `IF cond THEN X = .;` (or `.A` to `.Z`, or `._`, which
#' the reader treats as `.`) where `cond` is
#' one or more tests `X = number` joined by `OR`, all on the variable it
#' sets, as in `IF (X = 97 OR X = 98 OR X = 99) THEN X = .;`, or a list,
#' as in `IF X IN (97, 98, 99) THEN X = .;`. The tests
#' compare numbers, so `X = 9` matches a field of `9`, ` 9` or `09`. Other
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
#'   variable (with `.A` to `.Z`), and letters its format labels, are
#'   skipped. If a variable recodes more
#'   distinct codes to `.` than it has letters free, the read stops with
#'   an error; use `"setup"` for that file.
#' - `recodes = "none"` ignores the recodes, so the codes stay numbers
#'   with their labels.
#'
#' A letter means what that variable's labels say. The first code a
#' variable recodes to `.` takes the first letter the setup leaves free
#' for it (usually `.a`), so `.a` can stand for "Don't know" in one
#' column and "Refused" in another.
#'
#' @section Tagged NAs:
#' A tagged NA is haven's way of storing `.a` to `.z` in a double. It is
#' `NA` to R (`is.na()` is `TRUE`), and [haven::na_tag()] returns its
#' letter. A column with a tagged NA in the rows returned is a double, so
#' it can be a double in one read and an integer in another, depending on
#' `skip` and `n_max`. The `labels` attribute holds tagged NAs too, named
#' by their text.
#'
#' `haven::labelled(x, attr(x, "labels"))` makes a column into haven's
#' class. `haven::as_factor()` on that gives a factor with a level for
#' each label text, those on tagged NAs included, so reasons with
#' different labels stay apart. Tagged NAs with the same text share a
#' level, and one with no label is `NA`; when the letter itself matters,
#' keep the numeric column and use [haven::na_tag()]. Called on the plain
#' column, `haven::as_factor()` ignores the labels.
#'
#' With `factors = TRUE`, each column with a value label on at least one
#' code that is not missing becomes a factor. A factor cannot hold tagged
#' NAs, so they become plain `NA`, with a warning of class
#' `datparser_extended_missing` unless `warn_extended_missing = FALSE`.
#' A column whose labels are all on tagged NAs is not turned into a
#' factor. It keeps its type and any tags in the rows returned. To have both, read with `factors = FALSE` and make the
#' factor yourself, keeping the numeric column.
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
#' stays a comment, with a warning if it held such a rule. Each rule is
#' read as it would be uncommented: a recode (above) as a recode, and any
#' other, such as `IF X >= 97 THEN X = .;`, `IF Y = 1 THEN X = .;` or
#' `IF S = 'zz' THEN S = ' ';`, as a statement that runs under `"setup"`
#' and `"tagged"`. With `recodes = "none"` no commented rule runs. A
#' rule naming a variable that `INPUT` does not define, or with a
#' condition the reader does not run, is skipped with a warning. A code
#' that a live recode of the same variable names keeps the live recode.
#' A commented rule never makes a read fail. One that the setup's order
#' of statements, or the letters `.a` to `.z` under `"tagged"`, cannot
#' take is skipped with a warning.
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
#' shows up to eight messages, each cut to 100 characters, and the
#' tibble's `warnings` attribute holds them all in full, so
#' `attr(df, "warnings")` lists everything the reader
#' skipped or changed. With no messages there is no warning, and the
#' attribute is `NULL`. The messages are about:
#' - statements skipped (see [datparser_setup] for which), including
#'   commented recodes skipped under `include_commented_recodes = TRUE`;
#' - value labels skipped, such as ranges or `OTHER` in `VALUE`;
#' - a value label with stray quotes, such as `2 = ""DAY AFTER" PILL"`,
#'   read from its first quote to the last on its line when the rest of
#'   that line has no `=` and ends with a quoted string;
#' - `LABEL`, `FORMAT` or `IF` naming a variable no `INPUT` defines;
#' - `INPUT` reading a name twice (it keeps the first position and the
#'   last columns' values);
#' - `INPUT` reading two variables from ranges that run into each other,
#'   neither inside the other, such as 1-4 and 4-7, which usually
#'   means a misprinted column in the setup (both are still read as
#'   given); after 100 such pairs, one message says there are more;
#' - numeric fields that are not numbers, read as `NA`, with how many
#'   and the first record;
#' - string fields holding a NUL byte, where R ends the string, with how
#'   many and the first record;
#' - string fields of a UTF-8 data file whose columns cut a character,
#'   which shows as `U+FFFD`, with how many and the first record, and a
#'   text `IF` assigns that the string's columns cut inside a character,
#'   which is dropped;
#' - string fields that are a lone `.`, which SAS reads as blank and
#'   the reader keeps, when an `IF` compares that variable with a text
#'   for which the two differ, with how many and the first record (every
#'   record is counted, kept or not);
#' - an `INPUT` column past `LRECL`, which is always blank;
#' - records shorter than the last column `INPUT` reads (or than
#'   `LRECL`, if that is smaller), which often
#'   means the data file is not the one the setup describes;
#' - no record kept;
#' - a variable or value label holding a NUL byte, which R's strings end
#'   at;
#' - `DATA` data set options, `INFILE` options and `FILENAME` record
#'   options that are ignored, `RUN CANCEL`, and
#'   an `INPUT` that SAS would read from the next record.
#'
#' The messages about the data (fields that are not numbers, hold a NUL
#' or have a character cut, short records, no record kept) come first, then the value labels
#' with stray quotes, then the rest, in the warning and in the
#' attribute alike, so that a setup with many warnings cannot hide what
#' the data hold. After 1,000 warnings, one message says there are more.
#'
#' The messages about the data look at every record the setup keeps, not only the
#' rows `skip` and `n_max` return. The counts of fields that are not
#' numbers or hold a NUL cover only the columns `col_select` picks; the check for
#' short records and the setup's own messages cover the whole setup.
#'
#' A variable label with stray quotes, such as
#' `X = "WHETHER " SAME AS LAST MONTH" WAS ANSWERED"`, is read from its
#' first quote to its last without a warning.
#'
#' Messages quote the setup's text, so in them control characters and
#' the characters that reorder text on screen are written as escapes
#' such as `\u{1b}`.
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
#' An error stops the read, and nothing is returned. The reader's errors
#' have no class of their own, so catch them with
#' `tryCatch(..., error = )`. Most errors about a setup statement name
#' its line, such as `setup line 12: ...`, or `setup file 2 line 8: ...`
#' when `setup` has several files. [datparser_setup] lists what stops a
#' read. Also:
#' - `recodes = "tagged"` stops when a variable recodes more distinct
#'   codes to `.` than it has letters `.a` to `.z` free;
#' - a `col_select` naming a column the setup does not define gives
#'   tidyselect's error, of class `vctrs_error_subscript_oob` for a bare
#'   name, and through `tidyselect::all_of()` an `rlang_error` whose
#'   parent has that class;
#' - a missing file gives an error that names it, and an argument of
#'   the wrong type gives an error. `tidyselect::any_of()` in
#'   `col_select` skips names the setup lacks instead of stopping.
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
#' For 2017-2019, `2017_2019_FemRespSetup.sas` describes
#' `2017_2019_FemRespData.dat`. Earlier cycles name their files less
#' regularly; the table below pairs them.
#'
#' ```
#' library(datparser)
#' resp <- read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas")
#' preg <- read_fixed_width("2017_2019_FemPregData.dat", "2017_2019_FemPregSetup.sas")
#' ```
#'
#' @section Which setup reads which data file:
#' | Cycle | Setup | Data file |
#' |---|---|---|
#' | 1973 | `1973FemRespSetup.sas` | `1973NSFGData.dat` |
#' | 1976 | `1976FemRespSetup.sas`, `1976PregSetup.sas` | `1976NSFGData.dat` (both) |
#' | 1982 | `1982FemRespSetup.sas`, `1982PregSetup.sas` | `1982NSFGData.dat` (both) |
#' | 1988 | `1988FemRespSetup.sas` | `1988FemRespData.dat` |
#' | 1988 | `1988PregSetup.sas` | `1988PregData.dat` |
#' | 1995 | `1995FemRespSetup.sas` | `1995FemRespData.dat` |
#' | 1995 | `1995FemPregFile.sas` | `1995PregData.dat` |
#' | 2002 | `2002FemRespInput.sas`, `2002FemRespVarLabel.sas`, `2002FemRespValueLabel.sas` | `2002FemResp.dat` |
#' | 2002 | `2002FemPregInput.sas`, `2002FemPregVarLabel.sas`, `2002FemPregValueLabel.sas` | `2002FemPreg.dat` |
#' | 2006-2010 | `2006_2010_FemRespSetup.sas` | `2006_2010_FemResp.dat` |
#' | 2006-2010 | `2006_2010_FemPregSetup.sas` | `2006_2010_FemPreg.dat` |
#' | 2011-2013 to 2017-2019 | `<cycle>_FemRespSetup.sas` | `<cycle>_FemRespData.dat` |
#' | 2011-2013 to 2017-2019 | `<cycle>_FemPregSetup.sas` | `<cycle>_FemPregData.dat` |
#'
#' `<cycle>` is `2011_2013`, `2013_2015`, `2015_2017` or `2017_2019`.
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
#' Respondent files have thousands of variables. `col_select` returns
#' only the ones you name, and the reader scans only those (and any that
#' the setup's statements need), which is faster:
#' ```
#' read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas",
#'                  col_select = c(CASEID, tidyselect::starts_with("AGE")))
#' ```
#' `n_max = 0` returns every variable's name and labels with no rows.
#' It still scans every record, and warns about the data as a full read
#' would.
#'
#' @section Checking a read:
#' With `resp` read as above:
#' ```
#' nrow(resp)                        # against the count in CDC's codebook
#' anyDuplicated(resp$CASEID)        # 0: one row per respondent
#' attr(resp, "warnings")            # what the reader skipped
#' table(resp$X, useNA = "ifany")    # for a variable X you know
#' attr(resp$X, "labels")
#' ```
#' CDC's user guide and codebook for each cycle, on the NSFG pages of
#' CDC's site, give the number of respondents and pregnancies and each
#' variable's frequencies.
#'
#' Many reads warn, because `VALUE` ranges such as `1-5 = '...'` are
#' skipped and those codes get no label. A warning that many records are short, or
#' that many values are not numbers, is a reason to check that the setup
#' and data file are a pair (table above) and to look at the fields
#' named.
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
#' `read_dta()` on `.dta` files that pandas writes from the same `.dat`
#' files. From 2002 on, those files take their layout and labels from
#' CDC's Stata dictionaries and label programs (`.dct`, `.do`), a second
#' description of each file by CDC; for 1973 to 1995, which have no Stata
#' programs, they take them from the same SAS setups through a different
#' parser. Stata itself is not run. Both checks need CDC's files and run
#' only on a local copy.
#'
#' @seealso [read_fixed_width()], [datparser_missing]
#' @name datparser_nsfg
#' @aliases datparser-nsfg nsfg
NULL
