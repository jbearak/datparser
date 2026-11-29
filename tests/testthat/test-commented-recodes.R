# include_commented_recodes: missing-value recodes the setup has
# commented out, read only when asked. The setups are written here; what
# they should give follows from their text. The last test checks
# compat/fixed_width/commented_recodes.sas against asciiSetupReader.

write_setup <- function(lines, dir = tempfile()) {
  dir.create(dir, showWarnings = FALSE)
  path <- file.path(dir, "setup.sas")
  writeLines(lines, path)
  path
}

write_data <- function(lines) {
  path <- tempfile(fileext = ".dat")
  writeLines(lines, path)
  path
}

# Setup lines with commented-out recodes of AGE (block, two codes), Q1
# (one-line block, to .A) and INCOME (comment statement, no `;` needed
# inside), a live recode of Q2, and a comment with prose.
recode_lines <- function(comments = TRUE) {
  c(
    "PROC FORMAT;",
    "  VALUE agef 97='Refused' 98='DK';",
    "  VALUE q1f 1='Yes' 2='No' 9='Refused';",
    "RUN;",
    "DATA;",
    "INPUT ID 1-2 AGE 3-4 Q1 5 Q2 6 INCOME 7-9;",
    "LABEL AGE = 'Age';",
    "FORMAT AGE agef. Q1 q1f.;",
    "/* Don't run these unless you want the codes missing. */",
    if (comments) c(
      "/*",
      "IF (AGE = 97 OR AGE = 98) THEN AGE = .;",
      "*/",
      "/* IF Q1 = 9 THEN Q1 = .A; */",
      "* IF INCOME = -1 THEN INCOME = .;"
    ),
    "IF Q2 = 8 THEN Q2 = .;",
    "RUN;"
  )
}

recode_data <- function() write_data(c("013411  5", "029798 -1", "039829100", "044518 -1"))

test_that("by default, commented recodes stay comments", {
  setup <- write_setup(recode_lines())
  data <- recode_data()
  x <- read_fixed_width(data, setup)
  expect_null(attr(x, "warnings"))
  expect_identical(x$AGE, structure(c(34L, 97L, 98L, 45L), label = "Age", labels = c(Refused = 97, DK = 98)))
  expect_identical(as.vector(x$Q1), c(1L, 9L, 2L, 1L))
  expect_identical(x$Q2, c(1L, NA, 9L, NA))
  expect_identical(x$INCOME, c(5L, -1L, 100L, -1L))
  # The same as asking for them not to be read, and as the setup without
  # those comments.
  expect_identical(read_fixed_width(data, setup, include_commented_recodes = FALSE), x)
  expect_identical(read_fixed_width(data, write_setup(recode_lines(comments = FALSE))), x)
})

test_that("asked for, commented recodes are applied as recodes = 'setup' says", {
  setup <- write_setup(recode_lines())
  x <- read_fixed_width(recode_data(), setup, include_commented_recodes = TRUE)
  expect_null(attr(x, "warnings"))
  expect_identical(as.vector(x$AGE), c(34L, NA, NA, 45L))
  expect_identical(haven::na_tag(as.vector(x$Q1)), c(NA, "a", NA, NA))
  expect_identical(as.vector(x$Q1)[c(1, 3, 4)], c(1, 2, 1))
  expect_identical(x$INCOME, c(5L, NA, 100L, NA))
  # A code recoded to `.` loses its label; one recoded to .A moves to it.
  expect_identical(attr(x$AGE, "labels", exact = TRUE), NULL)
  q1 <- attr(x$Q1, "labels", exact = TRUE)
  expect_identical(names(q1), c("Yes", "No", "Refused"))
  expect_identical(haven::na_tag(unname(q1)), c(NA, NA, "a"))
  # The same as the setup with those comments' markers removed.
  uncommented <- sub("^[/]?[*] ?", "", sub(" ?[*]/$", "", recode_lines()))
  uncommented <- uncommented[nzchar(uncommented) & !grepl("^Don't", uncommented)]
  expect_identical(read_fixed_width(recode_data(), write_setup(uncommented)), x)
})

test_that("with recodes = 'tagged', commented codes take letters and keep their labels", {
  setup <- write_setup(recode_lines())
  x <- read_fixed_width(recode_data(), setup, recodes = "tagged", include_commented_recodes = TRUE)
  expect_identical(haven::na_tag(x$AGE), c(NA, "a", "b", NA))
  labels <- attr(x$AGE, "labels", exact = TRUE)
  expect_identical(names(labels), c("Refused", "DK"))
  expect_identical(haven::na_tag(unname(labels)), c("a", "b"))
  # The live recode of Q2 gets its letter as before.
  expect_identical(haven::na_tag(x$Q2), c(NA, "a", NA, "a"))
  # As factors, the tagged NAs become NA, with the usual warning.
  expect_warning(f <- read_fixed_width(recode_data(), setup, recodes = "tagged", factors = TRUE,
                                       include_commented_recodes = TRUE),
                 class = "datparser_extended_missing")
  # Q1's labels on numbers make it a factor; its .a is NA. AGE's labels
  # are all on tagged NAs now, so it stays a number.
  expect_identical(as.character(f$Q1), c("Yes", NA, "No", "Yes"))
  expect_identical(levels(f$Q1), c("Yes", "No"))
  expect_identical(haven::na_tag(f$AGE), c(NA, "a", "b", NA))
  expect_no_warning(read_fixed_width(recode_data(), setup, recodes = "tagged", factors = TRUE,
                                     warn_extended_missing = FALSE, include_commented_recodes = TRUE))
})

test_that("with recodes = 'none', asking for commented recodes changes nothing", {
  lines <- c(recode_lines(), "/* IF AGE IN (97) THEN AGE = .; */")
  setup <- write_setup(lines)
  off <- read_fixed_width(recode_data(), setup, recodes = "none")
  expect_identical(read_fixed_width(recode_data(), setup, recodes = "none", include_commented_recodes = TRUE), off)
  expect_null(attr(off, "warnings"))
})

test_that("commented rules of other forms run as they would uncommented", {
  rules <- c("IF INCOME >= 100 THEN INCOME = .;", "IF AGE IN (34, 45) THEN AGE = .;",
             "IF Q1 = 2 AND Q2 = 9 THEN Q2 = .;", "IF Q1 = 1 THEN INCOME = .B;")
  lines <- c(head(recode_lines(comments = FALSE), -2), "/*", rules, "*/", "RUN;")
  x <- read_fixed_width(recode_data(), write_setup(lines), include_commented_recodes = TRUE)
  expect_null(attr(x, "warnings"))
  expect_identical(as.vector(x$AGE), c(NA, 97L, 98L, NA))
  expect_identical(x$Q2, c(1L, 8L, NA, 8L))
  expect_identical(haven::na_tag(x$INCOME), c("b", NA, NA, "b"))
  expect_identical(as.vector(x$INCOME)[2], -1)
  uncommented <- c(head(recode_lines(comments = FALSE), -2), rules, "RUN;")
  expect_identical(read_fixed_width(recode_data(), write_setup(uncommented)), x)
})

test_that("commented rules the reader cannot run are skipped with a warning", {
  lines <- c(head(recode_lines(), -1), "/* IF INCOME >= 100 THEN WAGES = .; */", "RUN;")
  setup <- write_setup(lines)
  expect_warning(x <- read_fixed_width(recode_data(), setup, include_commented_recodes = TRUE),
                 class = "datparser_fixed_width_warning")
  expect_identical(attr(x, "warnings"),
                   "skipped commented line 16: IF INCOME >= 100 THEN WAGES = .; (it sets WAGES, which INPUT does not define)")
  expect_identical(x$INCOME, c(5L, NA, 100L, NA))
  # By default it is a comment like any other.
  expect_no_warning(read_fixed_width(recode_data(), setup))
})

test_that("prose and other commented SAS stay comments", {
  data <- write_data(c("1 9", "2 1"))
  for (comment in c("/* if X is 9 then X = . is set; it's in the codebook */",
                    "* If X was refused then X = .;",
                    "/* IF X = 9 THEN X = 3; */",
                    "/* IF X = 9 THEN DELETE; */")) {
    setup <- write_setup(c("DATA;", "INPUT ID 1 X 3;", comment))
    x <- read_fixed_width(data, setup, include_commented_recodes = TRUE)
    expect_identical(x$X, c(9L, 1L), label = comment)
    expect_null(attr(x, "warnings"), label = comment)
  }
  # A rule that a comment holds with anything else is not run.
  setup <- write_setup(c("DATA;", "INPUT ID 1 X 3;", "/* For example; IF X = 9 THEN X = .; */"))
  expect_warning(x <- read_fixed_width(data, setup, include_commented_recodes = TRUE),
                 "also holds `For example;`")
  expect_identical(x$X, c(9L, 1L))
})

test_that("commented recodes and commented formats are separate choices", {
  lines <- c("/*", "PROC FORMAT; VALUE xf 1='One' 9='Refused';", "*/", "DATA;", "INPUT ID 1 X 3;",
             "/*", "FORMAT X xf.;", "*/", "/* IF X = 9 THEN X = .; */")
  setup <- write_setup(lines)
  data <- write_data(c("1 9", "2 1"))
  both <- read_fixed_width(data, setup, recodes = "tagged", include_commented_recodes = TRUE)
  expect_identical(haven::na_tag(both$X), c("a", NA))
  expect_identical(names(attr(both$X, "labels", exact = TRUE)), c("One", "Refused"))
  formats_only <- read_fixed_width(data, setup, recodes = "tagged")
  expect_identical(as.vector(formats_only$X), c(9L, 1L))
  expect_identical(names(attr(formats_only$X, "labels", exact = TRUE)), c("One", "Refused"))
  recodes_only <- read_fixed_width(data, setup, recodes = "tagged", commented_formats = FALSE,
                                   include_commented_recodes = TRUE)
  expect_identical(haven::na_tag(recodes_only$X), c("a", NA))
  expect_identical(names(attr(recodes_only$X, "labels", exact = TRUE)), "9")
})

test_that("include_commented_recodes is TRUE or FALSE, and older calls still match", {
  setup <- write_setup(recode_lines())
  for (bad in list(NA, "TRUE", c(TRUE, FALSE), 1)) {
    expect_error(read_fixed_width(recode_data(), setup, include_commented_recodes = bad),
                 "`include_commented_recodes` must be TRUE or FALSE")
  }
  # Partial names that meant commented_formats and recodes still do.
  x <- read_fixed_width(recode_data(), setup, commented = FALSE, recode = "none")
  expect_identical(x, read_fixed_width(recode_data(), setup, commented_formats = FALSE, recodes = "none"))
})

test_that("commented recodes are read as asciiSetupReader reads them", {
  # compat/expected/commented_recodes.json: asciiSetupReader with its
  # commented rules (missing_values = "all") and without ("active").
  compat <- function(...) test_path("..", "..", "compat", ...)
  skip_if_not(file.exists(compat("expected", "commented_recodes.json")), "no checkout of datparser")
  skip_if_not_installed("jsonlite")
  theirs <- jsonlite::fromJSON(compat("expected", "commented_recodes.json"), simplifyVector = FALSE)
  values <- function(v) vapply(v, function(y) if (is.null(y)) NA_real_ else as.double(y), 0)
  data <- compat("fixed_width", "commented_recodes.dat")
  setup <- compat("fixed_width", "commented_recodes.sas")
  off <- read_fixed_width(data, setup)
  expect_null(attr(off, "warnings"))
  for (name in setdiff(names(theirs$active), "NAME")) {
    expect_identical(as.double(off[[name]]), values(theirs$active[[name]]), label = name)
  }
  on <- read_fixed_width(data, setup, include_commented_recodes = TRUE)
  expect_null(attr(on, "warnings"))
  # A string set to blank is NA there and "" here.
  for (name in setdiff(names(theirs$all), "NAME")) {
    expect_identical(as.double(on[[name]]), values(theirs$all[[name]]), label = name)
  }
  blank <- function(v) vapply(v, function(y) if (is.null(y)) "" else y, "")
  expect_identical(on$NAME, structure(blank(theirs$all$NAME), label = "Interviewer initials"))
  expect_identical(off$NAME, structure(blank(theirs$active$NAME), label = "Interviewer initials"))
})
