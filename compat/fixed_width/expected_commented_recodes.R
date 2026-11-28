# Read compat/fixed_width/commented_recodes.dat through
# commented_recodes.sas with asciiSetupReader (MIT), the oracle for
# fixed-width reads (ADR 0005), with its commented-out missing-value
# rules applied (missing_values = "all", its default) and left out
# ("active"), and write the values to
# compat/expected/commented_recodes.json (null for missing).
# read_fixed_width(include_commented_recodes = TRUE) applies the rules
# it reads as asciiSetupReader's "all" does; its default reads as
# "active". asciiSetupReader also applies the commented range rule on
# KIDS, which read_fixed_width skips with a warning, so tests compare
# KIDS only under "active".
# Run from the repository root:
#   Rscript compat/fixed_width/expected_commented_recodes.R
library(asciiSetupReader)
dir <- "compat/fixed_width"
data <- file.path(dir, "commented_recodes.dat")
setup <- file.path(dir, "commented_recodes.sas")
read <- function(missing_values) {
  x <- suppressMessages(read_ascii_setup(data, setup, use_value_labels = FALSE, use_clean_names = FALSE,
                                         missing_values = missing_values))
  lapply(as.list(x), function(v) lapply(v, function(y) if (is.na(y)) NULL else y))
}
out <- list(oracle = paste("asciiSetupReader", utils::packageVersion("asciiSetupReader")),
            all = read("all"), active = read("active"))
writeLines(jsonlite::toJSON(out, auto_unbox = TRUE, null = "null", digits = NA, pretty = TRUE),
           "compat/expected/commented_recodes.json")
