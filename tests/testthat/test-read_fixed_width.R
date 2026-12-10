# read_fixed_width reads fixed-width text through a SAS setup file (plan
# 0009, ADR 0039). What each value should be follows from the setup text
# written here. dtaparser is not loaded, so labelled columns are plain
# vectors with a `labels` attribute.

fw_setup <- c(
  "/* A setup in CDC's style */",
  "libname \"data-file-path\";",
  "PROC FORMAT;",
  "  VALUE sexf  1='(1) Boy' 2='(2) Girl' ;",
  "  VALUE kidsf 0='(0) None' 98='(98) DK' 99='(99) Not ascertained' ;",
  "DATA ;",
  "INFILE \"c:\\temp\\x.dat\" LRECL=6;",
  "INPUT ID 1-3 SEX 4 KIDS 5-6 ;",
  "LABEL ID = 'Case number' SEX = \"R's sex\"",
  paste0("  KIDS = '", strrep("k", 200), "' ;"),
  "IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;",
  "FORMAT SEX sexf. KIDS kidsf. ;",
  "RUN ;"
)
fw_data <- c("0011 2", "002298", "003199", "004199", "0052 0")

fw_files <- function(setup = fw_setup, data = fw_data) {
  dir <- tempfile()
  dir.create(dir)
  writeLines(setup, file.path(dir, "x.sas"))
  writeLines(data, file.path(dir, "x.dat"))
  c(data = file.path(dir, "x.dat"), setup = file.path(dir, "x.sas"))
}

test_that("setup mode applies the recodes as written", {
  f <- fw_files()
  expect_identical(unclass(read_fixed_width(f[["data"]], f[["setup"]])$KIDS)[1:5], c(2L, NA, NA, NA, 0L))
  df <- read_fixed_width(f[["data"]], f[["setup"]], factors = TRUE)
  expect_s3_class(df, "tbl_df")
  expect_named(df, c("ID", "SEX", "KIDS"))
  expect_identical(as.vector(df$ID), 1:5)
  expect_identical(as.character(df$SEX), c("(1) Boy", "(2) Girl", "(1) Boy", "(1) Boy", "(2) Girl"))
  # 98 and 99 are NA; their labels are gone, so the factor has one level.
  expect_identical(levels(df$KIDS), c("(0) None", "2"))
  expect_identical(as.character(df$KIDS), c("2", NA, NA, NA, "(0) None"))
  expect_identical(attr(df$ID, "label"), "Case number")
  expect_identical(attr(df$SEX, "label"), "R's sex")
  expect_identical(attr(df$KIDS, "label"), strrep("k", 200))
  expect_null(attr(df, "warnings"))
})

test_that("tagged mode keeps labelled missings, and factors defaults to FALSE", {
  f <- fw_files()
  df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "tagged")
  expect_type(df$KIDS, "double")
  expect_identical(haven::na_tag(df$KIDS), c(NA, "a", "b", "b", NA))
  expect_identical(is.na(df$KIDS), c(FALSE, TRUE, TRUE, TRUE, FALSE))
  labels <- attr(df$KIDS, "labels")
  expect_identical(names(labels), c("(0) None", "(98) DK", "(99) Not ascertained"))
  expect_identical(haven::na_tag(labels), c(NA, "a", "b"))
  # SEX has ordinary labels and no recodes: numbers and labels too.
  expect_identical(unclass(df$SEX)[1:2], c(1L, 2L))
  expect_warning(
    df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "tagged", factors = TRUE),
    class = "datparser_extended_missing"
  )
  expect_s3_class(df$KIDS, "factor")
})

test_that("recodes = \"none\" keeps the codes", {
  f <- fw_files()
  df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE)
  expect_identical(df$KIDS, structure(c(2L, 98L, 99L, 99L, 0L),
                                      labels = c(`(0) None` = 0, `(98) DK` = 98, `(99) Not ascertained` = 99),
                                      label = strrep("k", 200)))
  expect_error(read_fixed_width(f[["data"]], f[["setup"]], recodes = "letters"), "should be one of")
})

test_that("col_select, skip and n_max apply to the result", {
  f <- fw_files()
  df <- read_fixed_width(f[["data"]], f[["setup"]], col_select = c(KIDS, ID), skip = 1, n_max = 2)
  expect_named(df, c("KIDS", "ID"))
  expect_identical(as.vector(df$ID), 2:3)
})

test_that("warnings are one classed warning and an attribute", {
  setup <- c("PROC FORMAT; VALUE f 1-5='low';", "DATA; INPUT X 1;", sprintf("y%d = x * 2;", 1:10))
  f <- fw_files(setup, c("1", "2"))
  expect_warning(df <- read_fixed_width(f[["data"]], f[["setup"]]), class = "datparser_fixed_width_warning")
  expect_length(attr(df, "warnings"), 11)
  w <- tryCatch(read_fixed_width(f[["data"]], f[["setup"]]), warning = function(w) conditionMessage(w))
  expect_match(w, "3 more", fixed = TRUE)
  expect_lt(nchar(w), 1000)
})

test_that("errors name the setup line, and no file is written", {
  before <- list.files(tempdir(), all.files = TRUE, recursive = TRUE)
  f <- fw_files(c("DATA;", "INPUT X 1. ;"), "1")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]]), "setup line 2: INPUT form not supported")
  g <- fw_files()
  df <- read_fixed_width(g[["data"]], g[["setup"]])
  made <- setdiff(list.files(tempdir(), all.files = TRUE, recursive = TRUE), before)
  # Only the fixtures: each a directory and a file name under tempdir().
  expect_setequal(made, file.path(basename(dirname(c(f, g))), basename(c(f, g))))
})

test_that("tagged NAs are haven's, and a long label is kept whole", {
  skip_if_not_installed("haven")
  f <- fw_files(replace(fw_setup, 10, paste0("  KIDS = '", strrep("k", 400), "' ;")))
  df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "tagged")
  expect_identical(haven::na_tag(df$KIDS), c(NA, "a", "b", "b", NA))
  expect_identical(haven::na_tag(unname(attr(df$KIDS, "labels"))), c(NA, "a", "b"))
  expect_identical(attr(df$KIDS, "label"), strrep("k", 400))
})

# CDC's setups from 2006-2010 on put the PROC FORMAT step and the FORMAT
# statement each in a block comment; their lines end in CRLF until
# 2011-2013.
fw_commented <- c(
  "/*-----------------------------------------------",
  " | PROC FORMAT:  creates user-defined formats; FORMAT: attaches them.",
  " | Sections for PROC FORMAT and FORMAT have been commented out.",
  " |----------------------------------------------*/",
  "* SAS PROC FORMAT;",
  "/*",
  "PROC FORMAT;",
  "VALUE sexf 1 = 'Boy' 2 = 'Girl' ;",
  "VALUE kidsf 0 = 'None' 98 = 'DK' ;",
  "QUIT;",
  "*/",
  "* SAS DATA, INFILE, INPUT STATEMENTS;",
  "DATA;",
  "INFILE \"data-filename\" LRECL=5;",
  "INPUT ID 1-2 SEX 3 KIDS 4-5 ;",
  "* SAS LABEL STATEMENT;",
  "LABEL ID = 'Case' SEX = 'Sex' KIDS = 'Kids' ;",
  "* SAS FORMAT STATEMENT;",
  "/*",
  "FORMAT",
  "   SEX sexf.",
  "   KIDS kidsf. ;",
  "*/",
  "RUN ;"
)
fw_commented_data <- c("01100", "02298")

# Write lines with CRLF endings.
write_crlf <- function(lines, path) writeBin(charToRaw(paste0(lines, "\r\n", collapse = "")), path)

fw_crlf <- function(setup = fw_commented) {
  dir <- tempfile()
  dir.create(dir)
  write_crlf(setup, file.path(dir, "x.sas"))
  write_crlf(fw_commented_data, file.path(dir, "x.dat"))
  c(data = file.path(dir, "x.dat"), setup = file.path(dir, "x.sas"))
}

test_that("commented-out PROC FORMAT and FORMAT are read, unless commented_formats = FALSE", {
  f <- fw_crlf()
  df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE)
  expect_null(attr(df, "warnings"))
  expect_identical(attr(df$SEX, "labels"), c(Boy = 1, Girl = 2))
  expect_identical(attr(df$KIDS, "labels"), c(None = 0, DK = 98))
  expect_identical(as.vector(df$KIDS), c(0L, 98L))
  off <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE, commented_formats = FALSE)
  expect_null(attr(off$SEX, "labels"))
  expect_null(attr(off$KIDS, "labels"))
  expect_identical(as.vector(off$KIDS), as.vector(df$KIDS))
  expect_identical(attr(off$KIDS, "label"), "Kids")
  expect_error(read_fixed_width(f[["data"]], f[["setup"]], commented_formats = NA), "TRUE or FALSE")
})

test_that("a commented PROC FORMAT or a commented FORMAT alone is read", {
  only_proc <- fw_commented[-c(19, 23)]
  only_format <- fw_commented[-c(6, 11)]
  for (setup in list(only_proc, only_format)) {
    f <- fw_crlf(setup)
    df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE)
    expect_identical(attr(df$KIDS, "labels"), c(None = 0, DK = 98))
    off <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE, commented_formats = FALSE)
    expect_null(attr(off$KIDS, "labels"))
  }
})

test_that("a comment that mentions PROC FORMAT stays a comment", {
  # Read as code, each would end the DATA step before LABEL, or fail.
  for (comment in c("/* PROC FORMAT: see the codebook; */", "/* PROC FORMAT; VALUE labels are below */",
                    "/* FORMAT statements: below; */")) {
    setup <- replace(fw_commented, 16, comment)
    f <- fw_crlf(setup)
    df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE)
    expect_null(attr(df, "warnings"))
    expect_identical(attr(df$KIDS, "label"), "Kids")
  }
})

test_that("a setup in several files reads as the files joined", {
  # CDC's 2002 setups: the DATA step, LABEL, then PROC FORMAT and FORMAT.
  input <- c("FILENAME datafile 'x.dat' ;", "DATA &dataset ;", "INFILE datafile LRECL=5;",
             "INPUT ID $ 1-2 SEX 3 KIDS 4-5 ;", "RUN;")
  label <- c("LABEL", " /* SECTION A */", "  ID = \"RESPONDENT ID\"", "  KIDS = \"NUMBER OF KIDS\"", "  ;")
  value <- c("PROC FORMAT;", "VALUE SEXF 1 = \"BOY\" 2 = \"GIRL\" ;", "VALUE KIDSF 98 = \"DK\" ;", "RUN;",
             "FORMAT SEX SEXF. KIDS KIDSF. ;", "RUN;")
  dir <- tempfile()
  dir.create(dir)
  paths <- file.path(dir, c("Input.sas", "VarLabel.sas", "ValueLabel.sas", "all.sas"))
  write_crlf(input, paths[1])
  write_crlf(label, paths[2])
  write_crlf(value, paths[3])
  write_crlf(c(input, label, value), paths[4])
  write_crlf(fw_commented_data, file.path(dir, "x.dat"))
  read <- function(setup) {
    suppressWarnings(read_fixed_width(file.path(dir, "x.dat"), setup, recodes = "none", factors = FALSE))
  }
  files <- read(paths[1:3])
  joined <- read(paths[4])
  expect_identical(lapply(files, as.vector), lapply(joined, as.vector))
  expect_identical(lapply(files, attributes), lapply(joined, attributes))
  expect_identical(attr(files$SEX, "labels"), c(BOY = 1, GIRL = 2))
  expect_identical(attr(files$KIDS, "label"), "NUMBER OF KIDS")
  expect_null(attr(files, "warnings"))
  # Errors name a file by its place in `setup`.
  write_crlf(c("LABEL KIDS 3;"), paths[2])
  expect_error(read(paths[1:3]), "setup file 2 line 1: LABEL KIDS", fixed = TRUE)
  expect_error(read_fixed_width(file.path(dir, "x.dat"), character()), "one or more paths")
})

test_that("QUIT ends a PROC step like RUN", {
  f <- fw_files(c("DATA; INPUT X 1;", "PROC FORMAT; VALUE f 1='one'; QUIT;", "FORMAT X f.;"), c("1", "2"))
  df <- read_fixed_width(f[["data"]], f[["setup"]], recodes = "none", factors = FALSE)
  expect_null(attr(df, "warnings"))
  expect_identical(attr(df$X, "labels"), c(one = 1))
})

test_that("a label with stray quotes is read whole, without a warning", {
  setup <- c(
    "DATA; INPUT SALMX1 1 RING 2 C 3;",
    "LABEL",
    "  SALMX1 = \"FLAG INDICATING WHETHER \" SAME AS LAST MONTH\" WAS ORIGINAL ANSWER\"",
    "  RING = \"EVER USED RING OR \"NUVARING\"?\"",
    "  C 'no equals' ;"
  )
  dir <- tempfile()
  dir.create(dir)
  write_crlf(setup, file.path(dir, "x.sas"))
  write_crlf("123", file.path(dir, "x.dat"))
  expect_no_warning(df <- read_fixed_width(file.path(dir, "x.dat"), file.path(dir, "x.sas")))
  expect_identical(attr(df$SALMX1, "label"), "FLAG INDICATING WHETHER \" SAME AS LAST MONTH\" WAS ORIGINAL ANSWER")
  expect_identical(attr(df$RING, "label"), "EVER USED RING OR \"NUVARING\"?")
  expect_identical(attr(df$C, "label"), "no equals")
  expect_null(attr(df, "warnings"))
})

test_that("a value label with stray quotes is read whole, with a warning", {
  setup <- c(
    "PROC FORMAT; VALUE mf",
    "  1 = \"PILL\"",
    "  2 = \"\"DAY AFTER\" PILL\"",
    "  3 = \"OTHER\" ;",
    "DATA; INPUT M 1;",
    "FORMAT M mf.;"
  )
  dir <- tempfile()
  dir.create(dir)
  write_crlf(setup, file.path(dir, "x.sas"))
  write_crlf(c("2", "3"), file.path(dir, "x.dat"))
  expect_warning(
    df <- read_fixed_width(file.path(dir, "x.dat"), file.path(dir, "x.sas"), factors = FALSE),
    "VALUE mf: the label of 2 has stray quotes",
    class = "datparser_fixed_width_warning"
  )
  expect_identical(attr(df$M, "labels"), c(PILL = 1, "\"DAY AFTER\" PILL" = 2, OTHER = 3))
  expect_identical(
    attr(df, "warnings"),
    "line 3: VALUE mf: the label of 2 has stray quotes; read to the line's last quote: \"DAY AFTER\" PILL"
  )
  # Shown first among many skipped statements, and first in the
  # attribute, which lists the warnings in the order shown.
  write_crlf(c(paste0("X", 1:9, " = 1;"), setup), file.path(dir, "x.sas"))
  w <- tryCatch(read_fixed_width(file.path(dir, "x.dat"), file.path(dir, "x.sas"), factors = FALSE),
                datparser_fixed_width_warning = function(w) w)
  expect_match(conditionMessage(w), "The setup file was read with warnings:\n\\S+ line 12: VALUE mf: the label of 2 has stray quotes")
  expect_match(conditionMessage(w), "2 more; see")
  df <- suppressWarnings(read_fixed_width(file.path(dir, "x.dat"), file.path(dir, "x.sas"), factors = FALSE))
  expect_match(attr(df, "warnings")[1], "^line 12: VALUE mf")
})

test_that("ranges that run into each other warn, and are read as given", {
  f <- fw_files(c("DATA; INPUT Q1 1-4 Q2 4-7 Q 1-7 R 1;"), "1234567")
  expect_warning(
    df <- read_fixed_width(f[["data"]], f[["setup"]]),
    "INPUT reads Q1 from columns 1-4 and Q2 from columns 4-7; they share column 4",
    class = "datparser_fixed_width_warning"
  )
  expect_identical(attr(df, "warnings"), "INPUT reads Q1 from columns 1-4 and Q2 from columns 4-7; they share column 4")
  expect_identical(c(df$Q1, df$Q2, df$R), c(1234L, 4567L, 1L))
})
