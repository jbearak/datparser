# Run R code in a fresh R process with this session's library paths;
# returns its output lines. The code goes in a file and R_LIBS through
# the environment, since system2() quotes differently on Windows and
# ignores its `env` there.
fresh_r <- function(code, timeout = 0) {
  script <- tempfile(fileext = ".R")
  writeLines(code, script)
  old <- Sys.getenv("R_LIBS", unset = NA)
  Sys.setenv(R_LIBS = paste(.libPaths(), collapse = .Platform$path.sep))
  on.exit(if (is.na(old)) Sys.unsetenv("R_LIBS") else Sys.setenv(R_LIBS = old))
  rscript <- file.path(R.home("bin"), "Rscript")
  out <- suppressWarnings(system2(rscript, shQuote(script), stdout = TRUE, stderr = TRUE, timeout = timeout))
  # A child that crashes after printing what a test expects still fails.
  status <- attr(out, "status")
  if (!is.null(status) && status != 0) {
    stop("the fresh R exited with status ", status, ":\n", paste(out, collapse = "\n"))
  }
  out[!grepl("^OMP:", out)]
}
