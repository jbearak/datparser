#' datparser: read fixed-width text files through their SAS setup files
#'
#' Many public surveys come as a fixed-width text file (`.dat`) and a SAS
#' program (`.sas`, the "setup") that says which columns hold which
#' variable, what each variable and value means, and which codes are
#' missing. datparser reads the two together with one function,
#' [read_fixed_width()], and returns a tibble with labels attached. It
#' was written for CDC's National Survey of Family Growth (NSFG) and is
#' checked against every female respondent and pregnancy file from 1973 to
#' 2017-2019.
#'
#' @section A first read:
#' ```
#' df <- read_fixed_width("2017_2019_FemRespData.dat", "2017_2019_FemRespSetup.sas")
#' attr(df[[2]], "label")    # a variable label
#' attr(df[[2]], "labels")   # its value labels, if it has any
#' ```
#'
#' The example in [read_fixed_width()] writes a small setup and data file
#' and reads them, so you can run it without downloading anything.
#'
#' @section Help topics:
#' - [read_fixed_width()]: the function, its arguments and what it
#'   returns.
#' - [datparser_setup]: which SAS statements the reader runs, which it
#'   skips, and which stop it.
#' - [datparser_missing]: missing values, the three `recodes` modes,
#'   tagged NAs, and recodes or formats that a setup has commented out.
#' - [datparser_conditions]: the warnings and errors, and how to inspect,
#'   catch or silence them.
#' - [datparser_nsfg]: reading the NSFG from CDC's files, cycle by
#'   cycle.
#'
#' `news(package = "datparser")` lists the changes in each version.
#'
#' @section Other packages:
#' asciiSetupReader also reads text data through SAS (and SPSS) setup
#' files. By default it replaces codes with their value labels and names
#' columns by their variable labels; datparser keeps the codes and the
#' setup's names, and puts both kinds of label in attributes. It does
#' not run record-type selection,
#' `RECFM=F` records or a setup split across files, which some NSFG
#' cycles need. SAScii reads the `INPUT` columns of a setup but not its
#' labels or recodes. readr's `read_fwf()` reads fixed-width
#' files from column positions you give it, with no setup file.
#' [haven::labelled()] and [haven::na_tag()] work on the columns datparser
#' returns.
#'
#' @keywords internal
"_PACKAGE"
