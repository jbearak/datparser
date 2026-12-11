# Crafted setup and data files: each read is right, bounded or refused,
# never wrong, slow or a crash. The inputs are written here.

hostile_files <- function(setup, data) {
  dir <- tempfile()
  dir.create(dir)
  sas <- file.path(dir, "x.sas")
  dat <- file.path(dir, "x.dat")
  if (is.raw(setup)) writeBin(setup, sas) else writeBin(charToRaw(paste(setup, collapse = "\n")), sas)
  if (is.raw(data)) writeBin(data, dat) else writeBin(charToRaw(paste(data, collapse = "\n")), dat)
  c(data = dat, setup = sas)
}

test_that("a long IN list neither nests nor overflows the stack", {
  # Read in a fresh R: an overflow would end the process, not fail a test.
  f <- hostile_files(
    c("DATA; INPUT X 1-6;", paste0("IF X IN (", paste(1:300000, collapse = ","), ") THEN X = .;")),
    c("99999", "300001")
  )
  out <- fresh_r(sprintf(
    'x <- datparser::read_fixed_width("%s", "%s")$X; cat("got", is.na(x[1]), x[2], "\\n")',
    gsub("\\\\", "/", f[["data"]]), gsub("\\\\", "/", f[["setup"]])
  ))
  expect_true(any(out == "got TRUE 300001 "), info = paste(out, collapse = "\n"))
})

test_that("columns past the last a record may have are refused", {
  f <- hostile_files("DATA; INPUT A 1-2 B 18446744073709551615;", c("1199", "2299"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "is past 4294967295")
})

test_that("byte order marks and CR line ends are read", {
  bom <- as.raw(c(0xef, 0xbb, 0xbf))
  f <- hostile_files(c(bom, charToRaw("DATA; INPUT A 1-2 B 3-4;")), c(bom, charToRaw("1199\n2299\n")))
  df <- read_fixed_width(f[["data"]], f[["setup"]])
  expect_identical(df$A, c(11L, 22L))
  expect_identical(df$B, c(99L, 99L))
  f <- hostile_files("DATA; INPUT A 1-2 B 3-4;", charToRaw("1199\r2299\r3399\r"))
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$A, c(11L, 22L, 33L))
})

test_that("control characters from the setup reach messages escaped", {
  f <- hostile_files(c("DATA; INPUT A 1-2;", "TITLE2 '\033]0;title\007';", "FOO '\033[2J';"), "11")
  df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
  w <- attr(df, "warnings")
  expect_false(any(grepl("[\001-\037]", w)))
  expect_true(any(grepl("\\u{1b}[2J", w, fixed = TRUE)))
  f <- hostile_files(c("DATA; INPUT A 1-2;", "FOO '\u061c\u202e';"), "11")
  w <- attr(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]])), "warnings")
  expect_true(any(grepl("\\u{61c}\\u{202e}", w, fixed = TRUE)))
})

test_that("columns that share value labels share one vector", {
  f <- hostile_files(c(
    "PROC FORMAT; VALUE f 1='one' 2='two';",
    "DATA; INPUT A 1 B 2 C 3; FORMAT A B f.;"
  ), "121")
  df <- read_fixed_width(f[["data"]], f[["setup"]])
  expect_identical(attr(df$A, "labels"), c(one = 1, two = 2))
  expect_identical(attr(df$B, "labels"), attr(df$A, "labels"))
  expect_null(attr(df$C, "labels"))
  # Changing one column's labels leaves the other's alone.
  attr(df$A, "labels")[1] <- 9
  expect_identical(attr(df$B, "labels"), c(one = 1, two = 2))
  fa <- read_fixed_width(f[["data"]], f[["setup"]], factors = TRUE)
  expect_identical(levels(fa$B), c("one", "two"))
})

test_that("reads that would take too long or too much memory are refused", {
  # 3,000 variables over 100,000 empty lines.
  vars <- paste0("V", 1:3000)
  f <- hostile_files(c("DATA;", paste("INPUT", paste(vars, "1", collapse = " "), ";")), rep("", 100000))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "read fewer columns")
  expect_identical(nrow(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]], col_select = 1:3))), 99999L)
  # One long VALUE list given to 1,000 variables.
  labels <- paste0(1:1000, "='", strrep("x", 100), "'", collapse = " ")
  f <- hostile_files(c(
    paste("PROC FORMAT; VALUE f", labels, ";"),
    "DATA;", paste("INPUT", paste(vars[1:1000], "1", collapse = " "), ";"),
    paste("FORMAT", paste(vars[1:1000], collapse = " "), "f.;")
  ), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "bytes of value labels")
  expect_length(attr(read_fixed_width(f[["data"]], f[["setup"]], col_select = 1:2)$V2, "labels"), 1000)
})

test_that("a FIFO or a device is refused, not read until R hangs", {
  skip_on_os("windows")
  f <- hostile_files("DATA; INPUT A 1;", "1")
  fifo <- file.path(dirname(f[["data"]]), "fifo")
  skip_if(system2("mkfifo", shQuote(fifo)) != 0, "no mkfifo")
  # In a fresh R with a time limit: a FIFO that is read would block.
  out <- fresh_r(sprintf(
    'for (p in list(c(%1$s, %2$s), c(%3$s, %1$s), c("/dev/null", %2$s))) {
       cat(tryCatch({datparser::read_fixed_width(p[1], p[2]); "read"}, error = conditionMessage), "\n")
     }',
    encodeString(fifo, quote = '"'), encodeString(f[["setup"]], quote = '"'), encodeString(f[["data"]], quote = '"')
  ), timeout = 60)
  expect_identical(sum(grepl("not a regular file", out)), 3L, info = paste(out, collapse = "\n"))
})

test_that("no rows or no columns are read without touching R's empty vectors", {
  f <- hostile_files("DATA; INPUT A 1 B 2;", c("12", "34"))
  df <- read_fixed_width(f[["data"]], f[["setup"]], n_max = 0)
  expect_identical(dim(df), c(0L, 2L))
  df <- read_fixed_width(f[["data"]], f[["setup"]], col_select = character(0))
  expect_identical(dim(df), c(2L, 0L))
})

test_that("a name longer than 32 characters is refused", {
  f <- hostile_files(paste0("DATA; INPUT ", strrep("A", 33), " 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "longer than 32 characters")
})

test_that("warnings about the data are shown ahead of a setup's many warnings", {
  # 1,500 skipped statements used to fill the warnings, so the one saying
  # a field is not a number was dropped.
  f <- hostile_files(c("DATA; INPUT A 1-2;", rep("junk;", 1500)), c("1x", "22"))
  w <- tryCatch(read_fixed_width(f[["data"]], f[["setup"]]), warning = identity)
  expect_match(conditionMessage(w), "read with warnings:\n\\* A: 1 values are not numbers")
  df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
  expect_length(attr(df, "warnings"), 1001)
})

test_that("a predicate in col_select is an error, not a test of positions", {
  # where(is.character) saw the columns' positions, so it chose nothing.
  f <- hostile_files("DATA; INPUT N 1 S $ 2;", "1a")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]], col_select = tidyselect::where(is.character)), "predicate")
})

test_that("characters that hide or break a line are escaped in messages", {
  f <- hostile_files("DATA; INPUT A 1;\nFOO 'x y​z\U000E0041';", "1")
  w <- tryCatch(read_fixed_width(f[["data"]], f[["setup"]]), warning = identity)
  expect_match(conditionMessage(w), "x\\u{2028}y\\u{200b}z\\u{e0041}", fixed = TRUE)
})

test_that("the setup's text is compared and assigned in a Windows-1252 data file's encoding", {
  # The setup's text was compared with the data's bytes as UTF-8, so a
  # condition on an accented letter never held, and an assigned one came
  # out as two characters.
  utf8 <- function(x) charToRaw(enc2utf8(x))
  setup <- c(utf8("DATA; INPUT S $ 1 X 2 T $ 3-4;\nIF S = '\u00e9' THEN X = 9;\nIF S = '\u00e9' THEN T = '\u00e8\u20ac';"))
  f <- hostile_files(setup, as.raw(c(0xe9, 0x31, 0x20, 0x20, 0x0a, 0x61, 0x31, 0x20, 0x20)))
  df <- read_fixed_width(f[["data"]], f[["setup"]])
  expect_identical(df$S, c("\u00e9", "a"))
  expect_identical(df$X, c(9L, 1L))
  expect_identical(df$T, c("\u00e8\u20ac", ""))
  # One stray byte makes the whole file Windows-1252, and the setup's
  # text follows it.
  f <- hostile_files(utf8("DATA; INPUT K 1 S $ 2;\nIF K = 1 THEN S = '\u00e9';"), as.raw(c(0x31, 0x20, 0x0a, 0x32, 0xff)))
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$S, c("\u00e9", "\u00ff"))
  # Text Windows-1252 has no byte for is an error: its UTF-8 bytes would
  # match a field of three other characters.
  f <- hostile_files(utf8("DATA; INPUT S $ 1-3 X 4;\nIF S = '\u4e2d' THEN X = 9;"), as.raw(c(0xe4, 0xb8, 0xad, 0x31, 0x0a, 0xe9)))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "has a character that Windows-1252")
  # A commented recode with such text is skipped, as a commented rule
  # never makes a read fail.
  f <- hostile_files(utf8("DATA; INPUT S $ 1-3 X 4;\n/* IF S = '\u4e2d' THEN X = .; */"), as.raw(c(0xe4, 0xb8, 0xad, 0x31, 0x0a, 0xe9)))
  for (recodes in c("setup", "tagged")) {
    expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = recodes, include_commented_recodes = TRUE), "skipped commented")
    expect_identical(as.numeric(df$X), c(1, NA))
  }
})

test_that("a character cut by a field's columns is warned about", {
  f <- hostile_files("DATA; INPUT S $ 1-2 T $ 3-4;", charToRaw(enc2utf8("a\u00e9b")))
  w <- tryCatch(read_fixed_width(f[["data"]], f[["setup"]]), warning = identity)
  expect_match(conditionMessage(w), "S: 1 values have a character cut")
})

test_that("LRECL=0 is an error, and INPUT past LRECL is warned about", {
  # LRECL=0 without RECFM=F read every field as blank, without a word.
  f <- hostile_files("DATA; INFILE x LRECL=0; INPUT A 1-3;", c("123", "456"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "LRECL=0")
  f <- hostile_files("DATA; INFILE x LRECL=2; INPUT A 1-3;", c("123", "456"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "past LRECL=2")
  expect_identical(df$A, c(12L, 45L))
})

test_that("a variable named like a statement is assigned, not taken for the statement", {
  # RUN = ... ended the step, and the column was dropped without a word.
  for (name in c("RUN", "QUIT", "DATA", "PROC", "INFILE", "IF", "INPUT", "FORMAT", "LABEL")) {
    f <- hostile_files(sprintf("DATA; INPUT S $ 1; %s = INPUT(S, 1.);", name), "7")
    df <- read_fixed_width(f[["data"]], f[["setup"]])
    expect_identical(names(df), c("S", name))
    expect_identical(df[[name]], 7L)
  }
})

test_that("factors keep apart values that print alike with 15 digits", {
  f <- hostile_files("PROC FORMAT; VALUE f 0 = 'zero'; DATA; INPUT X 1-17; FORMAT X f.;", c("1.000000000000001", "1.000000000000002"))
  x <- read_fixed_width(f[["data"]], f[["setup"]], factors = TRUE)$X
  expect_identical(as.integer(x), 2:3)
  expect_identical(levels(x), c("zero", "1.0000000000000011", "1.000000000000002"))
  # Printing only the two alike with 17 digits made the second as the
  # third prints.
  f <- hostile_files("PROC FORMAT; VALUE f 0 = 'zero'; DATA; INPUT X 1-19; FORMAT X f.;", c("2000000000000000", "2000000000000005", "2000000000000005.25"))
  x <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]], factors = TRUE))$X
  expect_identical(as.integer(x), 2:4)
})

test_that("a column selected twice is read once, by its name", {
  # It came back twice, both named X, which dplyr refuses.
  f <- hostile_files("DATA; INPUT X 1 Y 2;", "12")
  df <- read_fixed_width(f[["data"]], f[["setup"]], col_select = c(First = X, Second = X))
  expect_identical(names(df), "X")
})

test_that("a missing file's name is printed with its control characters escaped", {
  f <- hostile_files("DATA; INPUT X 1;", "1")
  for (args in list(list("no\nsuch\033[31m", f[["setup"]]), list(f[["data"]], "no\nsuch\033[31m"))) {
    e <- tryCatch(do.call(read_fixed_width, args), error = identity)
    expect_s3_class(e, "error")
    expect_false(grepl("[[:cntrl:]]", conditionMessage(e)))
    expect_match(conditionMessage(e), "no such file: \"no\\nsuch\\033[31m\"", fixed = TRUE)
  }
})

test_that("a file with a non-ASCII name is read in a C locale, not a file named like its bytes", {
  # The path went to the reader as UTF-8, which a C locale gave as
  # d_<c3><a9>.dat, so that file was read instead.
  skip_on_os("windows")
  skip_if_not(l10n_info()$`UTF-8`, "the session is not UTF-8")
  f <- hostile_files("DATA; INPUT A 1;", "1")
  dir <- dirname(f[["data"]])
  writeLines("1", file.path(dir, "d_é.dat"))
  writeLines("9", file.path(dir, "d_<c3><a9>.dat"))
  writeLines("8", file.path(dir, "d_<U+00E9>.dat"))
  old <- Sys.getenv("LC_ALL", unset = NA)
  Sys.setenv(LC_ALL = "C")
  on.exit(if (is.na(old)) Sys.unsetenv("LC_ALL") else Sys.setenv(LC_ALL = old))
  out <- fresh_r(sprintf(
    'p <- list.files(%s, pattern = "^d_", full.names = TRUE)
     p <- p[!grepl("<", p, fixed = TRUE)]
     cat("read", datparser::read_fixed_width(p, %s)$A, "\n")',
    encodeString(dir, quote = '"'), encodeString(f[["setup"]], quote = '"')
  ))
  expect_true(any(out == "read 1 "), info = paste(out, collapse = "\n"))
})

test_that("an LRECL that is not one whole number is an error", {
  # LRECL=1-2 was read as 1, so four bytes gave four records, not two.
  f <- hostile_files("DATA; INFILE f RECFM=F LRECL=1-2; INPUT X 1;", charToRaw("1234"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "LRECL is not a whole number")
  f <- hostile_files("DATA; INFILE f LRECL=2*3; INPUT X 1;", "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "LRECL is not a whole number")
  # A number then the next option is read.
  f <- hostile_files("DATA; INFILE f RECFM=F LRECL=2 MISSOVER; INPUT X 1;", charToRaw("1234"))
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, c(1L, 3L))
})

test_that("INFILE FILEVAR= is an error", {
  # X was read from the data file given, not the file SRC names.
  setup <- "DATA; INFILE f; INPUT SRC $ 1 @; INFILE f FILEVAR=SRC; INPUT X 2;"
  f <- hostile_files(setup, c("a1", "b2"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "FILEVAR=")
  f <- hostile_files("DATA; INFILE f FILEVAR=SRC; INPUT X 2;", c("a1", "b2"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "FILEVAR=")
  # A file named FILEVAR is read.
  f <- hostile_files("DATA; INFILE filevar; INPUT X 2;", c("a1", "b2"))
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1:2)
})

test_that("a VALUE option list left open is an error", {
  # Its labels were taken as options, and every one was dropped.
  setup <- c("PROC FORMAT; VALUE f ( 1='one' 2='two';", "DATA; INPUT X 1; FORMAT X f.;")
  f <- hostile_files(setup, c("1", "2"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "VALUE f: its options")
  setup <- c("PROC FORMAT; VALUE f (1='one') 2='two';", "DATA; INPUT X 1; FORMAT X f.;")
  f <- hostile_files(setup, c("1", "2"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "VALUE f: its options")
  setup <- c("PROC FORMAT; VALUE f (MULTILABEL) 1='one' 2='two';", "DATA; INPUT X 1; FORMAT X f.;")
  f <- hostile_files(setup, c("1", "2"))
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(one = 1, two = 2))
})

test_that("a compared text that ends in a tab warns", {
  # The tab is dropped, as a field's trailing tabs and blanks are, so
  # the record "A " matches 'A<tab>' where SAS's would not.
  f <- hostile_files("DATA; INPUT S $ 1-2; IF S = 'A\t' THEN DELETE;", c("A ", "B "))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "trailing tab", class = "datparser_fixed_width_warning")
  expect_identical(df$S, "B")
  f <- hostile_files("DATA; INPUT S $ 1-2; IF S IN ('C', 'A\t') THEN S = 'Z';", c("A ", "B "))
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "trailing tab", class = "datparser_fixed_width_warning")
  f <- hostile_files("DATA; INPUT S $ 1-2; IF S = 'A' THEN S = 'Z\t';", c("A ", "B "))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "trailing tab", class = "datparser_fixed_width_warning")
  expect_identical(df$S, c("Z", "B"))
  # Trailing blanks do not warn.
  f <- hostile_files("DATA; INPUT S $ 1-2; IF S = 'A ' THEN DELETE;", c("A ", "B "))
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  # So does a commented recode the reader runs.
  f <- hostile_files("DATA; INPUT S $ 1-2; /* IF S = 'A\t' THEN S = ''; */", c("A ", "B "))
  expect_warning(
    df <- read_fixed_width(f[["data"]], f[["setup"]], include_commented_recodes = TRUE),
    "trailing tab", class = "datparser_fixed_width_warning"
  )
  expect_identical(df$S, c("", "B"))
})

test_that("a LABEL before INPUT defines its name for FORMAT's lists", {
  # SAS makes B a column at the LABEL, so `_NUMERIC_` in the FORMAT
  # after it takes B in, as it would after a LENGTH or FORMAT naming B.
  setup <- c("PROC FORMAT; VALUE yes 1='Yes'; RUN;", "DATA; LABEL B='Second'; FORMAT _NUMERIC_ yes.; INPUT A 1 B 2;")
  f <- hostile_files(setup, c("11", "10"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "LABEL names variables", class = "datparser_fixed_width_warning")
  expect_identical(attr(df$B, "labels"), c(Yes = 1))
  expect_identical(attr(df$B, "label"), "Second")
  expect_null(attr(df$A, "labels"))
  # A LABEL after INPUT changes nothing, and one naming a variable INPUT
  # never defines warns once.
  setup <- c("PROC FORMAT; VALUE yes 1='Yes'; RUN;", "DATA; INPUT A 1 B 2; LABEL B='Second' C='Third'; FORMAT _NUMERIC_ yes.;")
  f <- hostile_files(setup, c("11", "10"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "LABEL names C", class = "datparser_fixed_width_warning")
  expect_identical(attr(df$A, "labels"), c(Yes = 1))
  setup <- c("DATA; LABEL C='Third'; INPUT A 1;")
  f <- hostile_files(setup, "1")
  df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
  expect_length(grep("names C", attr(df, "warnings")), 1)
})

test_that("LABEL's names without = before INPUT take FORMAT's lists, and names INPUT never defines warn once", {
  setup <- c("PROC FORMAT; VALUE yes 1='Yes'; RUN;", "DATA; LABEL A 'First' B 'Second'; FORMAT _NUMERIC_ yes.; INPUT A 1 B 2;")
  f <- hostile_files(setup, c("11", "10"))
  df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(attr(df$B, "labels"), c(Yes = 1))
  expect_identical(attr(df$B, "label"), "Second")
  expect_identical(attr(df$A, "label"), "First")
  setups <- c(
    "DATA; LENGTH C 8; LABEL C='Third'; INPUT A 1;", "DATA; LABEL C='Third'; LENGTH C 8; INPUT A 1;",
    "DATA; LABEL C='Third'; FORMAT C 8.; INPUT A 1;", "DATA; FORMAT C 8.; LABEL C='Third'; INPUT A 1;"
  )
  for (setup in setups) {
    f <- hostile_files(setup, "1")
    df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
    expect_length(grep("names C", attr(df, "warnings")), 1)
  }
})

test_that("a LABEL before INPUT keeps the warning for a character FORMAT's length", {
  f <- hostile_files("DATA survey; LABEL S='Code'; FORMAT S $CHAR1.; INPUT S $ 1-2;", "AB")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "S's length", class = "datparser_fixed_width_warning")
  f <- hostile_files("DATA; LENGTH S $ 2; LABEL S='Code'; FORMAT S $CHAR1.; INPUT S $ 1-2;", "AB")
  df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
  expect_length(grep("S's length", attr(df, "warnings")), 0)
})

test_that("INFILE, FILENAME and OPTIONS settings that change the records read warn or are refused", {
  f <- hostile_files("DATA; INFILE 'x' DLM='09'x STOPOVER; INPUT S $ 1-2;", "AB")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "STOPOVER ignored", class = "datparser_fixed_width_warning")
  # The options CDC's setups use stay silent.
  f <- hostile_files("DATA; INFILE \"c:\\x.dat\" missover recfm=f lrecl=2 END=eof; INPUT S $ 1-2;", charToRaw("ABCD"))
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(df$S, c("AB", "CD"))
  f <- hostile_files("DATA; INFILE 'x' RECFM=U; INPUT S $ 1-2;", "AB")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "RECFM=U is read as lines", class = "datparser_fixed_width_warning")
  f <- hostile_files("DATA; INFILE 'x' RECFM=N LRECL=4; INPUT S $ 1-4;", charToRaw("AAAABBBB"))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "RECFM=N")
  f <- hostile_files(c("FILENAME waves ('w1.dat' 'w2.dat');", "DATA; INFILE waves; INPUT X 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  f <- hostile_files(c("FILENAME waves DISK ('w1.dat' 'w2.dat');", "FILENAME waves LIST;", "DATA; INFILE waves; INPUT X 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  # A FILENAME after it names one file again.
  f <- hostile_files(c("FILENAME w ('w1.dat' 'w2.dat');", "FILENAME w 'w3.dat';", "DATA; INFILE w; INPUT X 1;"), "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
  # A member of concatenated directories is one file.
  f <- hostile_files(c("FILENAME d ('dir1' 'dir2');", "DATA; INFILE d('x.dat'); INPUT X 1;"), "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
  f <- hostile_files(c("OPTIONS LRECL=1;", "DATA; INFILE 'r.dat' TRUNCOVER; INPUT S $ 1-2;"), "AB")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "OPTIONS' LRECL is ignored", class = "datparser_fixed_width_warning")
  f <- hostile_files(c("OPTIONS LRECL=32767 NOCENTER;", "DATA; INFILE 'x' LRECL=4; INPUT X 1;"), "1")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
})

test_that("VALUE options: MULTILABEL keeps the first label, and FUZZ= warns", {
  setup <- c("PROC FORMAT; VALUE g (MULTILABEL) 1='Adult' 1='All'; RUN;", "DATA; INPUT X 1; FORMAT X g.;")
  f <- hostile_files(setup, "1")
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(Adult = 1))
  setup <- c("PROC FORMAT; VALUE g (NOTSORTED DEFAULT=10) 1='Adult' 1='All'; RUN;", "DATA; INPUT X 1; FORMAT X g.;")
  f <- hostile_files(setup, "1")
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(All = 1))
  setup <- c("PROC FORMAT; VALUE score (FUZZ=.2) 2='Medium'; RUN;", "DATA; INPUT X 1-3; FORMAT X score.;")
  f <- hostile_files(setup, "2.1")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "ignored its FUZZ", class = "datparser_fixed_width_warning")
})

test_that("an assigned text that the string's length cuts to end in a tab warns", {
  f <- hostile_files(c("DATA; INPUT S $ 1-2;", "IF S='XX' THEN S='A\tB';", "IF S='A' THEN S='ZZ';"), "XX")
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "cuts to end in a tab", class = "datparser_fixed_width_warning")
  # Cut as Windows-1252 data, a byte for each character.
  f <- hostile_files(c("DATA; INPUT S $ 1-3;", "IF S='XXX' THEN S='A\u00e9\tB';"), as.raw(c(0x58, 0x58, 0x58, 0xe9, 0x0a)))
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "cuts to end in a tab", class = "datparser_fixed_width_warning")
  # UTF-8 data cut it before the character, to `Aé`.
  f <- hostile_files(c("DATA; INPUT S $ 1-3;", "IF S='XXX' THEN S='A\u00e9\tB';"), "XXX")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  f <- hostile_files(c("DATA; INPUT S $ 1-3;", "IF S='XXX' THEN S='A\tB';"), "XXX")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  # A compared text is not cut.
  f <- hostile_files(c("DATA; INPUT S $ 1-2 T $ 3;", "IF S='A\tB' THEN T='Z';"), "XXX")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
})

test_that("a list of files written in INFILE or FILENAME's quoted name is refused", {
  f <- hostile_files("DATA; INFILE '(\"w1.dat\" \"w2.dat\")'; INPUT X 1;", "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  f <- hostile_files("DATA; INFILE ('w1.dat' 'w2.dat'); INPUT X 1;", "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  f <- hostile_files(c("FILENAME w \"('w1.dat', 'w2.dat')\";", "DATA; INFILE w; INPUT X 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  # One name in the list, or a path that starts with `(`, is one file.
  f <- hostile_files("DATA; INFILE '(\"w1.dat\")'; INPUT X 1;", "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
  f <- hostile_files("DATA; INFILE '(w1) w2.dat'; INPUT X 1;", "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
  # Two lists of one file each name two files.
  f <- hostile_files("DATA; INFILE ('a.dat'); INPUT A 1 @; INFILE ('b.dat'); INPUT B 2;", "34")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "one data file is read")
  # A fileref in a list is a file too, and one naming a list is its files.
  for (setup in c("FILENAME b 'y.dat'; DATA; INFILE ('a.dat' b); INPUT X 1;",
                  "FILENAME b 'y.dat'; FILENAME c ('a.dat' b); DATA; INFILE c; INPUT X 1;",
                  "FILENAME b ('x.dat' 'y.dat'); FILENAME c (b); DATA; INFILE c; INPUT X 1;",
                  "FILENAME b ('x.dat' 'y.dat'); DATA; INFILE (b); INPUT X 1;")) {
    f <- hostile_files(setup, "1")
    expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "a list of files")
  }
  f <- hostile_files("FILENAME b 'a.dat'; FILENAME c (b); DATA; INFILE c; INPUT X 1;", "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
  # A wildcard names every file that matches.
  f <- hostile_files("DATA; INFILE 'dir/*.dat'; INPUT X 1;", "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "wildcard")
  f <- hostile_files("DATA; INFILE d('w?.dat'); INPUT X 1;", "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "wildcard")
  f <- hostile_files(c("FILENAME w 'dir/*.dat';", "DATA; INFILE w; INPUT X 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  f <- hostile_files(c("FILENAME w ('dir/*.dat');", "DATA; INFILE w; INPUT X 1;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "list of files")
  # A URL's `?` is not a wildcard.
  f <- hostile_files(c("FILENAME w URL 'https://example.org/x?year=2002';", "DATA; INFILE w; INPUT X 1;"), "1")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 1L)
})

test_that("an assigned text cut inside a UTF-8 character warns", {
  f <- hostile_files(c("DATA; INPUT S $ 1;", "IF S='X' THEN S='\u00e9';"), "X")
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "cut inside a character", class = "datparser_fixed_width_warning")
  expect_identical(df$S, "")
  f <- hostile_files(c("DATA; INPUT S $ 1-2;", "IF S='X' THEN S='\u00e9';"), "X ")
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(df$S, "\u00e9")
})

test_that("a lone . in a string field that an IF compares warns, and is kept as asciiSetupReader keeps it", {
  f <- hostile_files("DATA; INPUT S $ 1; IF S=' ' THEN DELETE;", c(".", "A"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "lone `.`", class = "datparser_fixed_width_warning")
  expect_identical(df$S, c(".", "A"))
  f <- hostile_files("DATA; INPUT S $ 1-2 X 3; IF S IN ('.', 'A') THEN X=9;", c(" .1", "A 1"))
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]]), "lone `.`", class = "datparser_fixed_width_warning")
  # A comparison that a blank and `.` both fail, or a `.` no IF compares, is quiet.
  f <- hostile_files("DATA; INPUT S $ 1; IF S='A' THEN DELETE;", c(".", "A"))
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  # A column INPUT() makes from the variable counts as reading it.
  f <- hostile_files("DATA; INPUT S $ 1; IF S=' ' THEN S='7'; X=INPUT(S,1.);", c(".", "1"))
  expect_warning(read_fixed_width(f[["data"]], f[["setup"]], col_select = "X"), "lone `.`", class = "datparser_fixed_width_warning")
  f <- hostile_files("DATA; INPUT S $ 1 T $ 2; IF T=' ' THEN DELETE;", c(".A", "AB"))
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
})

test_that("a format with decimals keeps the setup's value labels", {
  setup <- c("PROC FORMAT; VALUE flag 1='Yes'; RUN;", "DATA; INPUT X 1; FORMAT X flag8.2;")
  f <- hostile_files(setup, "1")
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(Yes = 1))
  # A SAS format with decimals stays quiet, and takes earlier labels away.
  f <- hostile_files("DATA; INPUT X 1; PROC FORMAT; RUN; FORMAT OTHER COMMA8.2;", "1")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  setup <- c("PROC FORMAT; VALUE flag 1='Yes'; RUN;", "DATA; INPUT X 1; FORMAT X flag.; FORMAT X COMMA8.2;")
  f <- hostile_files(setup, "1")
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_null(attr(df$X, "labels"))
  # A commented one is read as `flag8.` is: its labels were dropped.
  setup <- c("PROC FORMAT; VALUE flag 1='Yes'; RUN;", "DATA; INPUT X 1; /* FORMAT X flag8.2; */")
  f <- hostile_files(setup, "1")
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(attr(df$X, "labels"), c(Yes = 1))
  expect_null(attr(read_fixed_width(f[["data"]], f[["setup"]], commented_formats = FALSE)$X, "labels"))
  # A commented SAS format with decimals leaves the labels alone.
  for (comment in c("/* FORMAT X COMMA8.2 Y COMMA8.2; */", "/* FORMAT Y COMMA8.2 X 8.2; */")) {
    setup <- c("PROC FORMAT; VALUE flag 1='Yes'; RUN;", paste("DATA; INPUT X 1; FORMAT X flag.;", comment))
    f <- hostile_files(setup, "1")
    expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
    expect_identical(attr(df$X, "labels"), c(Yes = 1))
  }
  # Nor is one outside the DATA step skipped with a warning.
  f <- hostile_files("PROC FORMAT; VALUE flag 1='Yes'; RUN; /* FORMAT X COMMA8.2; */ DATA; INPUT X 1;", "1")
  expect_silent(read_fixed_width(f[["data"]], f[["setup"]]))
  # With the setup's decimal format, one that also gives a format without
  # decimals is read whole, as the same statement uncommented is.
  fmt <- "PROC FORMAT; VALUE flag 1='Yes'; RUN;"
  f <- hostile_files(c(fmt, "DATA; INPUT X 1 Y 2; FORMAT Y flag.; /* FORMAT X flag8.2 Y 8.; */"), "11")
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(attr(df$X, "labels"), c(Yes = 1))
  expect_null(attr(df$Y, "labels"))
  # One with none of the setup's formats stays a comment, as one of SAS
  # formats alone always has.
  for (comment in c("/* FORMAT X COMMA8.2 Y 8.; */", "/* FORMAT X 8.2 Y 8.; */")) {
    f <- hostile_files(c(fmt, paste("DATA; INPUT X 1 Y 2; FORMAT X flag. Y flag.;", comment)), "11")
    expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
    expect_identical(attr(df$X, "labels"), c(Yes = 1))
    expect_identical(attr(df$Y, "labels"), c(Yes = 1))
  }
  # Prose naming words no INPUT defines stays a comment: X was labelled,
  # and a word too long for a SAS name stopped the read.
  for (prose in c("added in 2020", "added in SAS 9.4", "explained in extraordinarilylongunrecognizedname 2020",
                    "superseded by extraordinarilylongunrecognizedname8.2",
                    "Y $extraordinarilylongunrecognizedname.",
                    "extraordinarilylongunrecognizedname8.2")) {
    f <- hostile_files(c(fmt, paste("DATA; INPUT X 1; /* FORMAT X flag8.2 was", prose, "; */")), "1")
    expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
    expect_null(attr(df$X, "labels"))
  }
  # A comment of decimal formats with a plain 8.2 still reads only the setup's.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1 Y 2; FORMAT Y flag.; /* FORMAT X flag8.2 Y 8.2; */"), "11")
  expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
  expect_identical(attr(df$X, "labels"), c(Yes = 1))
  expect_identical(attr(df$Y, "labels"), c(Yes = 1))
})

test_that("a missing number assigned to a string is refused, and a commented one skipped", {
  f <- hostile_files("DATA; INPUT S $ 1; IF S='X' THEN S=.A;", "X")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "missing number to the string S")
  f <- hostile_files("DATA; INPUT S $ 1; IF S='X' THEN S=.;", "X")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "missing number to the string S")
  f <- hostile_files("DATA; INPUT S $ 1; /* IF S='X' THEN S=.A; */", "X")
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]], include_commented_recodes = TRUE), "to a missing number",
                 class = "datparser_fixed_width_warning")
  expect_identical(df$S, "X")
  f <- hostile_files("DATA; INPUT S $ 1; IF S='X' THEN S=' ';", "X")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$S, "")
})

test_that("a numeric LENGTH before a string INPUT, and INPUT() widths outside 1 to 32, are refused", {
  f <- hostile_files("DATA; LENGTH S 8; INPUT S $ 1;", "A")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "LENGTH gives S the length of a number")
  f <- hostile_files("DATA; LENGTH R $ 1 S 8; INPUT S $ 1 R $ 2;", "AB")
  expect_error(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]])), "LENGTH gives S the length of a number")
  # Another DATA step's LENGTH is another data set's.
  f <- hostile_files("DATA first; LENGTH S 8; RUN; DATA second; INPUT S $ 1;", "A")
  expect_identical(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))$S, "A")
  f <- hostile_files("DATA first; INPUT S $ 1; DATA second; LENGTH S 8; INPUT S $ 1;", "A")
  expect_error(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]])), "LENGTH gives S the length of a number")
  f <- hostile_files("DATA; INPUT S $ 1; LENGTH S 8;", "A")
  expect_identical(suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))$S, "A")
  for (w in c("0", "33", "18446744073709551616")) {
    f <- hostile_files(sprintf("DATA; INPUT S $ 1; X=INPUT(S,%s.);", w), "7")
    expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "not 1 to 32")
  }
  f <- hostile_files("DATA; INPUT S $ 1; X=INPUT(S,32.);", "7")
  expect_identical(read_fixed_width(f[["data"]], f[["setup"]])$X, 7L)
})

test_that("prose in a commented PROC FORMAT or FORMAT leaves labels alone, and one that also gives `flag.` is read", {
  fmt <- "PROC FORMAT; VALUE flag 1='Yes'; RUN;"
  # A comment that also gives `flag.` is read whole, though it names Y
  # before INPUT does, and whether VALUE comes before it or after. It is
  # quiet: INPUT defines Y, in the order the comment names it. A name
  # INPUT never defines, or another order, warns as uncommented.
  for (setup in list(c(fmt, "DATA; INPUT X 1 @; /* FORMAT X flag8.2 Y flag.; */ INPUT Y 2;"),
                     c("DATA; INPUT X 1 @; /* FORMAT X flag8.2 Y flag.; */ INPUT Y 2;", fmt))) {
    f <- hostile_files(setup, "11")
    expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
    expect_identical(attr(df$X, "labels"), c(Yes = 1))
    expect_identical(attr(df$Y, "labels"), c(Yes = 1))
  }
  # In a comment of decimal formats, a format with no name before it is prose.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1;", "/* FORMAT X flag8.2 retired.; */"), "1")
  expect_null(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"))
  # One that also gives `flag.` is read whole, the loose format ignored.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1;", "/* FORMAT X flag. 8.; */"), "1")
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(Yes = 1))
  # Uncommented, the loose format is ignored, as before.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1; FORMAT X flag. 8.;"), "1")
  expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(Yes = 1))
  # A PROC FORMAT header of prose.
  live <- "PROC FORMAT; VALUE flag 1='Current'; RUN;"
  for (header in c("PROC FORMAT is shown here for reference", "PROC FORMAT MAXLABLEN=40 (shown here for reference)",
                   "PROC FORMAT CNTLOUT=work.f (shown here for reference)", "PROC FORMAT MAXLABLEN=obsolete",
                   "PROC FORMAT MAXLABLEN=40 . obsolete", "PROC FORMAT MAXSELEN=40 .a")) {
    f <- hostile_files(c(live, sprintf("/* %s; VALUE flag 1='Retired'; RUN; */", header), "DATA; INPUT X 1; FORMAT X flag.;"), "1")
    expect_identical(attr(read_fixed_width(f[["data"]], f[["setup"]])$X, "labels"), c(Current = 1))
  }
  # Its options are still read.
  for (header in c("PROC FORMAT", "proc format library=x", "PROC FORMAT LIB=w.c", "PROC FORMAT LIBRARY='c:\\f' CNTLOUT=a.b FMTLIB",
                   "PROC FORMAT NOREPLACE PAGE MAXLABLEN=40", "PROC FORMAT CNTLOUT=work.f(keep=label start)")) {
    f <- hostile_files(c(live, sprintf("/* %s; VALUE flag 1='Retired'; RUN; */", header), "DATA; INPUT X 1; FORMAT X flag.;"), "1")
    # A second library warns that the last definition is used.
    df <- suppressWarnings(read_fixed_width(f[["data"]], f[["setup"]]))
    expect_identical(attr(df$X, "labels"), c(Retired = 1))
  }
})

test_that("a quoted list of one file is that file, and INFILE (f) has no options", {
  spellings <- c("'a.dat'", "'(\"a.dat\")'", "('a.dat')")
  for (a in spellings) for (b in spellings) {
    f <- hostile_files(sprintf("DATA; INFILE %s; INPUT A 1 @; INFILE %s; INPUT B 2;", a, b), "34")
    expect_identical(as.list(read_fixed_width(f[["data"]], f[["setup"]])), list(A = 3L, B = 4L))
  }
  f <- hostile_files("DATA; INFILE 'a.dat'; INPUT A 1 @; INFILE '(\"b.dat\")'; INPUT B 2;", "34")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "names 'b.dat', and an earlier INFILE 'a.dat'")
  for (ref in c("f", "obs")) {
    f <- hostile_files(sprintf("FILENAME %s 'a.dat'; DATA; INFILE (%s); INPUT X 1;", ref, ref), "1")
    expect_silent(df <- read_fixed_width(f[["data"]], f[["setup"]]))
    expect_identical(df$X, 1L)
  }
})

test_that("a commented FORMAT giving `flag.` and a format with decimals is read whole", {
  fmt <- "PROC FORMAT; VALUE flag 1='Yes' 2='No'; RUN;"
  # A name INPUT never defines warns, X keeps its labels, and 8.2 takes
  # W's away.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1 Y 2 W 3; FORMAT W flag.; /* FORMAT X flag. W 8.2 GONE flag.; */"), c("123", "213"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "FORMAT names GONE, which INPUT does not define",
                 class = "datparser_fixed_width_warning")
  expect_identical(attr(df$X, "labels"), c(Yes = 1, No = 2))
  expect_null(attr(df$W, "labels"))
  # Before INPUT, it warns that SAS orders the columns otherwise.
  f <- hostile_files(c(fmt, "DATA; /* FORMAT X flag. W 8.2; */ INPUT X 1 Y 2 W 3;"), c("123", "213"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "before INPUT defines",
                 class = "datparser_fixed_width_warning")
  expect_identical(attr(df$X, "labels"), c(Yes = 1, No = 2))
  # The setup's decimal format there gives its labels too.
  f <- hostile_files(c(fmt, "DATA; INPUT X 1 Y 2; /* FORMAT X flag. Y flag8.2 GONE flag.; */"), "12")
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), "FORMAT names GONE",
                 class = "datparser_fixed_width_warning")
  expect_identical(attr(df$Y, "labels"), c(Yes = 1, No = 2))
})
