# Time read_fixed_width() against asciiSetupReader on a synthetic file:
# the 200 records of compat/fixed_width/synthetic.dat repeated to
# 1,000,000, read through compat/fixed_width/synthetic.sas. Both apply the
# setup's labels, value labels and missing-value recodes. readr's
# read_fwf(), which reads the columns only, is timed too, given the
# columns of the setup's INPUT statement. The README quotes this
# script's output. Run from the repository root:
#
#   Rscript scripts/bench-fixed-width.R
library(datparser)

reps <- 5000
dir <- tempfile("bench")
dir.create(dir)
dat <- file.path(dir, "big.dat")
lines <- readLines("compat/fixed_width/synthetic.dat")
writeLines(rep(lines, reps), dat)
setup <- "compat/fixed_width/synthetic.sas"
cat(sprintf("%s records, %.0f MB, %d columns\n", format(length(lines) * reps, big.mark = ",", scientific = FALSE),
            file.size(dat) / 1e6, ncol(read_fixed_width(dat, setup, n_max = 1))))

time <- function(label, expr) {
  expr <- substitute(expr)
  runs <- vapply(1:3, function(i) system.time(suppressMessages(suppressWarnings(eval(expr))))[["elapsed"]], 0)
  cat(sprintf("%-40s %6.2f s (best of 3)\n", label, min(runs)))
}

time("datparser::read_fixed_width", read_fixed_width(dat, setup))
time("datparser::read_fixed_width, 5 columns",
     read_fixed_width(dat, setup, col_select = c(CASEID, Q01, AGE1, INCOME, WEIGHT)))
if (requireNamespace("asciiSetupReader", quietly = TRUE)) {
  time("asciiSetupReader::read_ascii_setup", asciiSetupReader::read_ascii_setup(dat, setup))
}
if (requireNamespace("readr", quietly = TRUE)) {
  # The columns of the setup's INPUT statement, from the setup itself.
  input <- regmatches(readLines(setup), regexpr("^ {8}[A-Z].*", readLines(setup)))
  spec <- regmatches(input, gregexpr("[A-Z0-9_]+ (\\$ )?[0-9]+(-[0-9]+)?", input))
  spec <- unlist(spec)
  cols <- regmatches(spec, regexpr("[0-9]+(-[0-9]+)?$", spec))
  start <- as.integer(sub("-.*", "", cols))
  end <- as.integer(sub(".*-", "", cols))
  positions <- readr::fwf_positions(start, end, sub(" .*", "", spec))
  time("readr::read_fwf (columns only)",
       readr::read_fwf(dat, positions, show_col_types = FALSE, progress = FALSE, lazy = FALSE))
}
cat(sprintf("%s, R %s, %s\n", utils::sessionInfo()$running, getRversion(), Sys.info()[["machine"]]))
