# Time read_fixed_width() against asciiSetupReader and readr on two
# synthetic files, and measure read_fixed_width()'s peak memory. The
# README and ?datparser quote this script's output. Run from the
# repository root:
#
#   Rscript scripts/bench-fixed-width.R
#
# - long: the 200 records of compat/fixed_width/synthetic.dat repeated to
#   1,000,000 (31 columns), read through compat/fixed_width/synthetic.sas.
# - wide: 10,000 records of 3,000 two-digit variables, each with a value
#   label and a recode of 99 to `.`, as in an NSFG respondent file.
#
# datparser and asciiSetupReader read the columns from the setup and
# apply its labels, value labels and recodes. readr's read_fwf() reads
# the same column positions, given to it, and nothing else. Memory is the
# peak resident size of a child R process, measured with /usr/bin/time
# where it exists (macOS or Linux), less that of a child that only loads
# datparser.
library(datparser)
set.seed(1)
dir <- tempfile("bench")
dir.create(dir)

long <- local({
  dat <- file.path(dir, "long.dat")
  writeLines(rep(readLines("compat/fixed_width/synthetic.dat"), 5000), dat)
  setup <- "compat/fixed_width/synthetic.sas"
  # The columns of the setup's INPUT statement, from the setup itself.
  input <- regmatches(readLines(setup), regexpr("^ {8}[A-Z].*", readLines(setup)))
  spec <- unlist(regmatches(input, gregexpr("[A-Z0-9_]+ (\\$ )?[0-9]+(-[0-9]+)?", input)))
  cols <- regmatches(spec, regexpr("[0-9]+(-[0-9]+)?$", spec))
  list(name = "long", dat = dat, setup = setup,
       start = as.integer(sub("-.*", "", cols)), end = as.integer(sub(".*-", "", cols)),
       names = sub(" .*", "", spec), some = c("CASEID", "Q01", "AGE1", "INCOME", "WEIGHT"))
})

wide <- local({
  k <- 3000
  n <- 10000
  names <- sprintf("V%04d", seq_len(k))
  start <- 2 * seq_len(k) - 1
  setup <- file.path(dir, "wide.sas")
  writeLines(c(
    "PROC FORMAT;", "  VALUE yn 1='Yes' 2='No' 99='Not ascertained';", "RUN;",
    "DATA;", "INPUT", sprintf("  %s %d-%d", names, start, start + 1), ";",
    sprintf("IF (%s = 99) THEN %s = .;", names, names),
    "FORMAT", paste0("  ", names, " yn."), ";"
  ), setup)
  dat <- file.path(dir, "wide.dat")
  values <- matrix(sample(c(" 1", " 2", "99"), n * k, TRUE, c(.6, .35, .05)), n, k)
  writeLines(do.call(paste0, as.data.frame(values)), dat)
  list(name = "wide", dat = dat, setup = setup, start = start, end = start + 1,
       names = names, some = names[1:5])
})

time <- function(label, expr) {
  expr <- substitute(expr)
  runs <- vapply(1:3, function(i) system.time(suppressMessages(suppressWarnings(eval(expr))))[["elapsed"]], 0)
  cat(sprintf("  %-44s %6.2f s (best of 3)\n", label, min(runs)))
}

# Peak resident memory, in MB, of a child R process running `code`.
peak <- function(code) {
  bin <- "/usr/bin/time"
  if (!file.exists(bin)) return(NA)
  flag <- if (Sys.info()[["sysname"]] == "Darwin") "-l" else "-v"
  out <- suppressWarnings(system2(bin, c(flag, file.path(R.home("bin"), "Rscript"), "-e", shQuote(code)),
                                  stdout = TRUE, stderr = TRUE))
  line <- grep("maximum resident set size", out, ignore.case = TRUE, value = TRUE)
  if (!length(line)) return(NA)
  n <- as.numeric(regmatches(line, regexpr("[0-9]+", line)))
  if (flag == "-l") n / 1e6 else n / 1e3   # macOS gives bytes, GNU time kilobytes
}

for (s in list(long, wide)) {
  cat(sprintf("%s: %s records, %s columns, %.0f MB\n", s$name,
              format(length(readLines(s$dat)), big.mark = ","), format(length(s$names), big.mark = ","),
              file.size(s$dat) / 1e6))
  time("datparser::read_fixed_width", read_fixed_width(s$dat, s$setup))
  time("datparser::read_fixed_width, 5 columns", read_fixed_width(s$dat, s$setup, col_select = s$some))
  if (requireNamespace("asciiSetupReader", quietly = TRUE)) {
    time("asciiSetupReader::read_ascii_setup", asciiSetupReader::read_ascii_setup(s$dat, s$setup))
  }
  if (requireNamespace("readr", quietly = TRUE)) {
    positions <- readr::fwf_positions(s$start, s$end, s$names)
    time("readr::read_fwf (columns only)",
         readr::read_fwf(s$dat, positions, show_col_types = FALSE, progress = FALSE, lazy = FALSE))
  }
  base <- peak("library(datparser)")
  read <- sprintf("suppressWarnings(x <- datparser::read_fixed_width('%s', '%s'%%s))", s$dat, s$setup)
  some <- sprintf(", col_select = c(%s)", paste0("'", s$some, "'", collapse = ", "))
  for (m in list(c("full read", ""), c("n_max = 0", ", n_max = 0"), c("5 columns", some))) {
    cat(sprintf("  %-44s %6.0f MB above R with datparser loaded\n", paste("memory,", m[1]),
                peak(sprintf(read, m[2])) - base))
  }
}
cat(sprintf("%s, R %s, %s\n", utils::sessionInfo()$running, getRversion(), Sys.info()[["machine"]]))
