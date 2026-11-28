# NSFG cross-format test: datparser::read_fixed_width() on CDC's .dat file
# and SAS setup against dtaparser::read_dta() on a .dta file made from the
# same .dat file, for each NSFG female respondent and pregnancy file that
# CDC publishes as fixed-width text (1973 to 2017-2019).
#
# This file is the same in jbearak/datparser (tests/testthat/) and
# jbearak/dta-parser (r/dtaparser/tests/testthat/); keep the two copies
# identical. Beside each, nsfg-counterpart.dcf pins the other package to
# a commit on its main branch: install that one, and test this
# repository's package as installed from the working tree. Neither
# package needs the other at run time, and neither DESCRIPTION names it.
#
# The synthetic tests at the end always run. The NSFG tests run only when
# these are set, since the data are CDC's and are never committed:
#
#   NSFG_DIR        CDC's .dat files
#   NSFG_SETUP_DIR  CDC's SAS setups (.sas)
#   NSFG_STATA_DIR  CDC's Stata dictionaries and label programs (.dct, .do)
#   NSFG_DTA_DIR    the .dta files, with their .json provenance, that
#                   dta-parser's bench/nsfg/make.py makes with pandas
#   NSFG_PAIRS      optional: comma-separated stems, such as 2017_2019_FemPreg
#   NSFG_REPORT     optional: a file to write the per-pair report to
#
# Each directory is searched recursively by CDC's file name. The .dta of
# 2002 on is made from CDC's .dct and .do, so its layout and labels come
# from a second CDC source; the .dta of 1973 to 1995 is made from the same
# SAS setup through another parser (make.py's), as CDC publishes no Stata
# programs for them. pandas, haven and asciiSetupReader stay the
# independent references: haven reads every .dta here too, and
# datparser's scripts/check-nsfg.R compares read_fixed_width with
# asciiSetupReader.
#
# What must agree: rows, column names (ignoring case: CDC's SAS and Stata
# programs spell them differently), the respondent and pregnancy keys,
# every value and missing position (strings and IDs case-sensitive), and
# each column's value labels, code by code, unobserved codes included,
# with the label text compared ignoring case. A difference is allowed only
# where CDC's own programs or the .dta storage type prove it, checked here
# at run time:
#
#   - float storage: the .dct reads the column as float, so the .dta holds
#     the value rounded to single precision; compared after that rounding.
#   - label sources: for one code, datparser's label is the SAS program's
#     and the .dta's is the .do file's, and the two programs differ (a
#     range or no entry for the code in one, other text in the other).
#   - SAS data step: the setup corrects a value (IF id = k THEN v = 's'),
#     derives a column, or reads a record-type field, which datparser
#     applies or keeps and make.py does not.
#
# Variable labels are reported, not compared: pandas cuts them to 80
# characters, and CDC's two programs word many of them differently.

nsfg_pairs <- function() {
  p <- function(stem, dat, setup, keys, rows, stata = NULL) {
    list(stem = stem, dat = dat, setup = paste0(setup, ".sas"), keys = keys, rows = rows,
         dct = if (!is.null(stata)) paste0(stata, ".dct"), do = if (!is.null(stata)) paste0(stata, ".do"))
  }
  out <- list(
    p("1973_FemResp", "1973NSFGData.dat", "1973FemRespSetup", "INT_ID", 9797),
    p("1976_FemResp", "1976NSFGData.dat", "1976FemRespSetup", "RESPID", 8611),
    p("1976_Preg", "1976NSFGData.dat", "1976PregSetup", c("ID", "BPREC1"), 23042),
    p("1982_FemResp", "1982NSFGData.dat", "1982FemRespSetup", "CASEID", 7969),
    p("1982_Preg", "1982NSFGData.dat", "1982PregSetup", c("CASEID", "BPREC"), 13768),
    p("1988_FemResp", "1988FemRespData.dat", "1988FemRespSetup", "CASEID", 8450),
    p("1988_Preg", "1988PregData.dat", "1988PregSetup", c("SEQNUM", "PREG_NUM"), 15759),
    p("1995_FemResp", "1995FemRespData.dat", "1995FemRespSetup", "CASEID", 10847),
    p("1995_Preg", "1995PregData.dat", "1995FemPregFile", c("CASEID", "PREGORDR"), 21332),
    p("2002_FemPreg", "2002FemPreg.dat", paste0("2002FemPreg", c("Input", "VarLabel", "ValueLabel")),
      c("CASEID", "PREGORDR"), 13593, "2002FemPreg"),
    p("2002_FemResp", "2002FemResp.dat", paste0("2002FemResp", c("Input", "VarLabel", "ValueLabel")),
      "CASEID", 7643, "2002FemResp")
  )
  rows <- list(c(20492, 12279), c(9543, 5601), c(9358, 5699), c(9553, 5554), c(10215, 6141))
  years <- c("2006_2010", "2011_2013", "2013_2015", "2015_2017", "2017_2019")
  for (i in seq_along(years)) {
    y <- years[i]
    data <- if (y == "2006_2010") c("FemPreg", "FemResp") else c("FemPregData", "FemRespData")
    out <- c(out, list(
      p(paste0(y, "_FemPreg"), paste0(y, "_", data[1], ".dat"), paste0(y, "_FemPregSetup"),
        c("CASEID", "PREGORDR"), rows[[i]][1], paste0(y, "_FemPregSetup")),
      p(paste0(y, "_FemResp"), paste0(y, "_", data[2], ".dat"), paste0(y, "_FemRespSetup"),
        "CASEID", rows[[i]][2], paste0(y, "_FemRespSetup"))))
  }
  stats::setNames(out, vapply(out, `[[`, "", "stem"))
}

# Text of a CDC program: UTF-8 if it is, else Windows-1252, as
# read_fixed_width reads a setup.
nsfg_text <- function(paths) {
  text <- unlist(lapply(paths, function(f) {
    t <- readLines(f, warn = FALSE)
    if (all(validUTF8(t))) t else iconv(t, "windows-1252", "UTF-8")
  }))
  paste(text, collapse = "\n")
}

# Statements of a program, split at semicolons outside double quotes.
# SAS block comments are not dropped: from 2006-2010 on, CDC wraps the
# PROC FORMAT step and FORMAT statement in them.
nsfg_statements <- function(text, comments = FALSE) {
  chars <- strsplit(text, "")[[1]]
  quoted <- cumsum(chars == '"') %% 2 == 1
  cut <- which(chars == ";" & !quoted)
  starts <- c(1, cut + 1)
  ends <- c(cut - 1, length(chars))
  out <- substring(text, starts, ends)
  if (!comments) out <- gsub("/\\*|\\*/", " ", out)
  trimws(out[nzchar(trimws(out))])
}

# Statements of a Stata .do file: by line, or at semicolons after
# `#delimit ;` until `#delimit cr`.
nsfg_do_statements <- function(text) {
  lines <- strsplit(gsub("\r", "", gsub("/\\*.*?\\*/", " ", text, perl = TRUE)), "\n")[[1]]
  delim <- grepl("^\\s*#delimit", lines)
  seg <- cumsum(delim)
  semi <- c(FALSE, grepl("^\\s*#delimit\\s*;", lines[delim]))[seg + 1]
  out <- character()
  for (m in unique(seg)) {
    part <- lines[seg == m & !delim]
    out <- c(out, if (semi[seg == m][1]) nsfg_statements(paste(part, collapse = "\n")) else trimws(part))
  }
  out[nzchar(out) & !startsWith(out, "*")]
}

# Evidence from CDC's programs for one pair.
nsfg_evidence <- function(sas_text, do_text = NULL, dct_text = NULL) {
  st <- nsfg_statements(sas_text)
  # FORMAT statements: variable -> format name.
  fmt <- character()
  for (s in st[grepl("^format\\s", st, ignore.case = TRUE)]) {
    toks <- strsplit(sub("^format\\s+", "", s, ignore.case = TRUE), "\\s+")[[1]]
    pending <- character()
    for (t in toks) {
      if (grepl("\\.$", t)) {
        fmt[toupper(pending)] <- toupper(sub("\\.$", "", t))
        pending <- character()
      } else {
        pending <- c(pending, t)
      }
    }
  }
  value_blocks <- list()
  for (s in st[grepl("^(proc\\s+format\\s*)?value\\s", st, ignore.case = TRUE)]) {
    s <- sub("^proc\\s+format\\s*", "", s, ignore.case = TRUE)
    name <- toupper(sub("(?is)^value\\s+(\\$?\\w+).*", "\\1", s, perl = TRUE))
    value_blocks[[name]] <- paste(value_blocks[[name]], sub("^value\\s+\\$?\\w+", "", s, ignore.case = TRUE))
  }
  do_blocks <- list()
  do_sets <- character()
  if (!is.null(do_text)) {
    dst <- nsfg_do_statements(do_text)
    for (s in dst) {
      if (grepl("^label\\s+define\\s", s)) {
        name <- sub("(?s)^label\\s+define\\s+(\\S+).*", "\\1", s, perl = TRUE)
        do_blocks[[name]] <- paste(do_blocks[[name]], sub("^label\\s+define\\s+\\S+", "", s))
      } else if (grepl("^label\\s+values\\s", s)) {
        toks <- strsplit(sub("^label\\s+values\\s+", "", s), "\\s+")[[1]]
        do_sets[toupper(toks[-length(toks)])] <- toks[length(toks)]
      }
    }
  }
  floats <- character()
  if (!is.null(dct_text)) {
    m <- regmatches(dct_text, gregexpr("_column\\(\\d+\\)\\s+float\\s+\\w+", dct_text))[[1]]
    floats <- toupper(sub(".*float\\s+", "", m))
  }
  list(statements = st, raw_statements = nsfg_statements(sas_text, comments = TRUE), fmt = fmt, value_blocks = value_blocks, do_blocks = do_blocks,
       do_sets = do_sets, floats = floats, has_do = !is.null(do_text), fw_warnings = character())
}

nsfg_escape <- function(s) gsub("([][{}()+*^$|\\\\?.])", "\\\\\\1", s)

# Whether a program's block gives code `code` the text `text` (NA: no
# entry for the code), ignoring case. SAS writes `code = "text"`, Stata
# `code "text"`; either may quote with ' or ". The closing quote must end
# the entry: what follows is the next entry or the end of the block.
# A block holds one entry per line (`key = "text"` or `key "text"`, the
# key a code, a range or `.`), with a Stata option such as `, modify`
# dropped. Any other layout is not read for evidence, so its differences
# fail.
nsfg_block_lines <- function(block, sas) {
  lines <- trimws(strsplit(block, "\n")[[1]])
  lines <- sub("\\s*,\\s*(add|modify|replace|nofix)(\\s+(add|modify|replace|nofix))*$", "", lines)
  lines <- lines[nzchar(lines)]
  sep <- if (sas) "\\s*=\\s*" else "\\s+"
  key <- "[-.$\\w]+(\\s*-\\s*[-.\\w]+)?"
  one <- grepl(paste0("^", key, sep, "([\"']).*\\2$"), lines, perl = TRUE) &
    !grepl(paste0("[\"']\\s*", key, sep, "[\"']"), lines, perl = TRUE)
  if (all(one)) lines else NULL
}

nsfg_block_says <- function(block, code, text, sas) {
  if (is.null(block)) return(is.na(text))
  sep <- if (sas) "\\s*=\\s*" else "\\s+"
  # A later entry for a code replaces an earlier one (Stata's
  # `label define ..., modify`).
  lines <- nsfg_block_lines(block, sas)
  if (is.null(lines)) return(FALSE)
  start <- paste0("^", nsfg_escape(code), sep, "[\"']")
  lines <- lines[grepl(start, lines, perl = TRUE)]
  if (is.na(text)) return(!length(lines))
  length(lines) > 0 &&
    grepl(paste0(start, nsfg_escape(tolower(text)), "[\"']$"), tolower(lines[length(lines)]), perl = TRUE)
}

# Codes of a SAS VALUE block that read_fixed_width reported it could not
# read: CDC's setup holds a malformed quoted label there (such as
# `20 = ""MORNING AFTER" PILLS ..."`), which ends the string early, and the
# reader warned that it skipped the rest as a label key. Those are the
# code whose label starts with "" and the code that the skipped key text
# swallowed.
nsfg_warned_codes <- function(warnings, block_name, block) {
  if (is.null(block)) return(character())
  w <- regmatches(warnings, regexec(paste0("VALUE ", nsfg_escape(block_name), ": skipped the label of (.*): Stata labels"), warnings, ignore.case = TRUE))
  keys <- vapply(w[lengths(w) == 2], `[`, "", 2)
  keys <- keys[grepl("['\"]", keys)]
  if (!length(keys)) return(character())
  # code -> what read_fixed_width must give it: "" for the code whose
  # label opens with "", no label (NA) for the code the key swallowed.
  swallowed <- sub(".*?(-?\\d+)$", "\\1", keys[grepl("\\d$", keys)], perl = TRUE)
  opened <- regmatches(block, gregexpr("(^|\\n)\\s*-?\\d+\\s*=\\s*\"\"[^\"\\s]", block, perl = TRUE))[[1]]
  opened <- sub("^\\s*(-?\\d+).*", "\\1", opened)
  c(stats::setNames(rep("", length(opened)), opened),
    stats::setNames(rep(NA_character_, length(swallowed)), swallowed))
}

# One column's labels as code -> text.
nsfg_labels <- function(x) {
  l <- attr(x, "labels", exact = TRUE)
  if (is.null(l)) return(character())
  stats::setNames(names(l), format(as.numeric(unclass(l)), scientific = FALSE, trim = TRUE, digits = 15))
}

nsfg_float32 <- function(x) {
  ok <- !is.na(x)
  x[ok] <- readBin(writeBin(x[ok], raw(), size = 4), "double", n = sum(ok), size = 4)
  x
}

# Compare one column pair; returns problems and the differences that the
# evidence explains, by reason.
nsfg_compare <- function(fw, dta, keys, ev = NULL, floats = character(), dta_from_sas = FALSE) {
  problems <- character()
  explained <- list()
  bad <- function(...) problems <<- c(problems, paste0(...))
  why <- function(reason, what) explained[[reason]] <<- c(explained[[reason]], what)
  stats <- list(values = 0, label_columns = 0, label_codes = 0, exact_label_columns = 0,
                case_only_columns = character(), var_label_differ = 0)
  for (side in list(list("read_fixed_width", names(fw)), list("read_dta", names(dta)))) {
    dup <- side[[2]][duplicated(toupper(side[[2]]))]
    if (length(dup)) bad(side[[1]], " has names that differ only in case: ", paste(dup, collapse = ", "))
  }
  names(fw) <- toupper(names(fw))
  names(dta) <- toupper(names(dta))
  if (nrow(fw) != nrow(dta)) bad("rows: read_fixed_width ", nrow(fw), ", read_dta ", nrow(dta))
  st <- if (!is.null(ev)) ev$statements else character()
  for (v in setdiff(names(fw), names(dta))) {
    # A record-type field the setup reads with INPUT ... @; or a column a
    # data step derives (v = ...;): datparser keeps them, make.py does not.
    held <- grepl(paste0("^input\\s+", v, "\\s+\\d+(-\\d+)?\\s*\\$?\\s*@$"), st, ignore.case = TRUE)
    inputs <- st[grepl("^(else\\s+)?input\\s", st, ignore.case = TRUE)]
    read <- any(grepl(paste0("(^|\\s)", v, "(\\s|$)"), inputs, ignore.case = TRUE))
    derived <- !read & grepl(paste0("^", v, "\\s*="), st, ignore.case = TRUE)
    if (dta_from_sas && any(held)) why("SAS record-type field", v)
    else if (dta_from_sas && any(derived)) why("SAS data step derives it", v)
    else bad(v, ": only in read_fixed_width")
  }
  for (v in setdiff(names(dta), names(fw))) bad(v, ": only in read_dta")
  if (nrow(fw) != nrow(dta)) return(list(problems = problems, explained = explained, stats = stats))
  keys <- toupper(keys)
  if (!all(keys %in% names(fw)) || !all(keys %in% names(dta))) {
    bad("keys ", paste(keys, collapse = ", "), " missing")
  } else {
    for (k in keys) {
      if (!identical(as.character(unclass(fw[[k]])), as.character(unclass(dta[[k]])))) bad("key ", k, " differs")
    }
    if (anyDuplicated(as.data.frame(lapply(fw[keys], unclass)))) bad("keys are not unique in read_fixed_width")
    if (anyDuplicated(as.data.frame(lapply(dta[keys], unclass)))) bad("keys are not unique in read_dta")
  }
  # SAS data-step corrections: IF id = k THEN v = 's'.
  fixes <- regmatches(st, regexec("(?i)^if\\s+(\\w+)\\s*=\\s*(-?\\d+)\\s+then\\s+(\\w+)\\s*=\\s*'([^']*)'$", st, perl = TRUE))
  fixes <- fixes[lengths(fixes) == 5]
  for (v in intersect(names(fw), names(dta))) {
    x <- fw[[v]]
    y <- dta[[v]]
    stats$values <- stats$values + length(x)
    if (is.character(x) != is.character(y)) {
      bad(v, ": read_fixed_width gives ", class(x)[1], ", read_dta ", class(y)[1])
      next
    }
    if (is.character(x)) {
      x <- as.character(x)
      y <- as.character(unclass(y))
    } else {
      x <- as.double(unclass(x))
      y <- as.double(unclass(y))
    }
    na <- is.na(x) != is.na(y)
    if (any(na)) bad(v, ": missing in different rows (", sum(na), ")")
    diff <- which(!na & !is.na(x) & x != y)
    if (length(diff) && v %in% floats) {
      still <- diff[nsfg_float32(x[diff]) != y[diff]]
      if (length(diff) > length(still)) why("float storage (single precision)", paste0(v, " (", length(diff) - length(still), " rows)"))
      diff <- still
    }
    if (length(diff) && dta_from_sas) {
      for (f in fixes) {
        if (toupper(f[4]) != v || !toupper(f[2]) %in% names(fw)) next
        id <- as.character(unclass(fw[[toupper(f[2])]]))
        hit <- diff[which(id[diff] == f[3] & x[diff] == f[5])]
        # The .dta must hold what the .dat says there, before the correction.
        hit <- hit[vapply(hit, function(i) identical(y[i], nsfg_raw_field(ev, v, i)), TRUE)]
        if (length(hit)) why("SAS data step corrects it", paste0(v, " (", length(hit), " rows)"))
        diff <- setdiff(diff, hit)
      }
    }
    if (length(diff)) bad(v, ": values differ in ", length(diff), " rows")
    # Value labels, code by code.
    a <- nsfg_labels(fw[[v]])
    b <- nsfg_labels(dta[[v]])
    if (length(a) || length(b)) {
      stats$label_columns <- stats$label_columns + 1
      codes <- union(names(a), names(b))
      stats$label_codes <- stats$label_codes + length(codes)
      ta <- unname(a[codes])
      tb <- unname(b[codes])
      if (!identical(ta, tb)) stats$exact_label_columns <- stats$exact_label_columns + 1
      same <- !is.na(ta) & !is.na(tb) & tolower(ta) == tolower(tb)
      if (all(same) && !identical(ta, tb)) stats$case_only_columns <- c(stats$case_only_columns, v)
      # Each program's block for this column: none if the program attaches
      # no set to it; a set it names but does not define is no evidence.
      found <- FALSE
      if (!is.null(ev) && ev$has_do) {
        name <- if (length(ev$fmt)) ev$fmt[v] %|% NA else v
        set <- ev$do_sets[v] %|% NA
        sas_block <- if (!is.na(name)) ev$value_blocks[[name]]
        do_block <- if (!is.na(set)) ev$do_blocks[[set]]
        found <- (is.na(name) || (!is.null(sas_block) && !is.null(nsfg_block_lines(sas_block, TRUE)))) &&
          (is.na(set) || (!is.null(do_block) && !is.null(nsfg_block_lines(do_block, FALSE))))
      }
      for (i in which(!same)) {
        ok <- found && nsfg_block_says(sas_block, codes[i], ta[i], sas = TRUE) &&
          nsfg_block_says(do_block, codes[i], tb[i], sas = FALSE)
        warned <- if (!ok && found && !is.null(sas_block)) nsfg_warned_codes(ev$fw_warnings, name, sas_block) else character()
        if (codes[i] %in% names(warned) && identical(ta[i], unname(warned[codes[i]])) &&
            nsfg_block_says(do_block, codes[i], tb[i], sas = FALSE)) {
          why("malformed SAS label, which read_fixed_width warned about", paste0(v, " ", codes[i]))
          next
        }
        if (ok) {
          why("CDC's SAS and Stata programs label the code differently", paste0(v, " ", codes[i]))
        } else {
          bad(v, ": label of ", codes[i], " differs: read_fixed_width ",
              if (is.na(ta[i])) "none" else paste0("\"", ta[i], "\""), ", read_dta ",
              if (is.na(tb[i])) "none" else paste0("\"", tb[i], "\""))
        }
      }
    }
    la <- attr(fw[[v]], "label", exact = TRUE) %|% ""
    lb <- attr(dta[[v]], "label", exact = TRUE) %|% ""
    if (!identical(la, lb)) stats$var_label_differ <- stats$var_label_differ + 1
  }
  list(problems = problems, explained = explained, stats = stats)
}

# The text of column v in record i of the .dat, by its INPUT position;
# only where every record is a row (no record-type selection).
nsfg_raw_field <- function(ev, v, i) {
  # Comments dropped; the column must be read exactly once.
  st <- trimws(gsub("/\\*.*?\\*/", " ", ev$raw_statements, perl = TRUE))
  inputs <- st[grepl("^(else\\s+)?input\\s", st, ignore.case = TRUE)]
  pattern <- paste0("(?i)(?<!\\S)", v, "\\s+\\$?\\s*(\\d+)-(\\d+)")
  pos <- unlist(regmatches(inputs, gregexpr(pattern, inputs, perl = TRUE)))
  if (length(pos) != 1 || is.null(ev$dat) || any(grepl("@$", ev$statements))) return(NA_character_)
  from_to <- as.integer(regmatches(pos, regexec("(\\d+)-(\\d+)$", pos))[[1]][2:3])
  line <- readLines(ev$dat, n = i, warn = FALSE)[i]
  trimws(substr(line, from_to[1], from_to[2]))
}

`%|%` <- function(a, b) if (is.null(a) || length(a) == 0 || is.na(a[1])) b else a[[1]]

# ---------------------------------------------------------------- NSFG

nsfg_find <- local({
  cache <- list()
  function(dir, name) {
    if (is.null(cache[[dir]])) cache[[dir]] <<- list.files(dir, recursive = TRUE, full.names = TRUE)
    hits <- cache[[dir]][basename(cache[[dir]]) == name]
    if (length(hits) > 1 && length(unique(tools::md5sum(hits))) > 1) stop(name, ": differing copies under ", dir)
    if (length(hits)) hits[1] else NA_character_
  }
})

nsfg_counterpart <- function() {
  pin <- read.dcf(test_path("nsfg-counterpart.dcf"))[1, ]
  if (!"Subdir" %in% names(pin)) pin[["Subdir"]] <- ""
  pkg <- pin[["Package"]]
  if (!requireNamespace(pkg, quietly = TRUE)) {
    stop(pkg, " is not installed: install the pinned commit with remotes::install_github(\"",
         pin[["Repository"]], "@", pin[["Ref"]], "\"",
         if (nzchar(pin[["Subdir"]])) paste0(", subdir = \"", pin[["Subdir"]], "\""), ")")
  }
  sha <- utils::packageDescription(pkg)$RemoteSha %|% ""
  if (!identical(sha, pin[["Ref"]]) && Sys.getenv("NSFG_ALLOW_UNPINNED") != "1") {
    stop(pkg, " is not the pinned commit ", pin[["Ref"]], " (installed: ",
         if (nzchar(sha)) sha else "no RemoteSha", "); set NSFG_ALLOW_UNPINNED=1 to use it anyway")
  }
  c(pin, Installed = if (nzchar(sha)) sha else "unpinned")
}

nsfg_env <- function() {
  env <- Sys.getenv(c("NSFG_DIR", "NSFG_SETUP_DIR", "NSFG_STATA_DIR", "NSFG_DTA_DIR"))
  if (!all(nzchar(env))) return(NULL)
  as.list(env)
}

nsfg_read <- function(pair, env) {
  dat <- nsfg_find(env$NSFG_DIR, pair$dat)
  setup <- vapply(pair$setup, function(s) nsfg_find(env$NSFG_SETUP_DIR, s), "")
  dta <- nsfg_find(env$NSFG_DTA_DIR, paste0(pair$stem, ".dta"))
  json <- sub("\\.dta$", ".json", dta)
  if (anyNA(c(dat, setup, dta))) return(NULL)
  prov <- jsonlite::fromJSON(json)
  # The .dta must be the one make.py wrote, from these very CDC files.
  expect_identical(prov$dta_md5, unname(tools::md5sum(dta)), label = paste(pair$stem, ".dta MD5 against its .json"))
  expect_identical(prov$sources$data$md5, unname(tools::md5sum(dat)), label = paste(pair$stem, ".dat MD5"))
  if (is.null(pair$dct)) {
    expect_identical(prov$sources$sas$md5, unname(tools::md5sum(setup[1])), label = paste(pair$stem, "SAS setup MD5"))
  }
  dct <- do <- NULL
  if (!is.null(pair$dct)) {
    dct <- nsfg_find(env$NSFG_STATA_DIR, pair$dct)
    do <- nsfg_find(env$NSFG_STATA_DIR, pair$do)
    if (anyNA(c(dct, do))) return(NULL)
    for (k in c("dct", "do")) {
      expect_identical(prov$sources[[k]]$md5, unname(tools::md5sum(get(k))), label = paste(pair$stem, k, "MD5"))
    }
  }
  read_fixed_width <- getExportedValue("datparser", "read_fixed_width")
  read_dta <- getExportedValue("dtaparser", "read_dta")
  read_meta <- getExportedValue("dtaparser", "read_meta")
  fw <- suppressWarnings(read_fixed_width(dat, setup, recodes = "none"))
  d <- read_dta(dta)
  meta <- read_meta(dta)$variables
  floats <- toupper(meta$name[meta$storage == "float"])
  ev <- nsfg_evidence(nsfg_text(setup),
                      if (!is.null(do)) nsfg_text(do),
                      if (!is.null(dct)) nsfg_text(dct))
  ev$dat <- dat
  ev$fw_warnings <- as.character(unlist(attr(fw, "warnings", exact = TRUE)))
  # Float storage is allowed only where the .dct reads the column as float.
  if (!is.null(dct)) floats <- intersect(floats, ev$floats) else floats <- character()
  list(fw = fw, dta = d, ev = ev, floats = floats, dta_path = dta, prov = prov,
       dta_from_sas = is.null(dct),
       md5 = c(dat = unname(tools::md5sum(dat)), dta = unname(tools::md5sum(dta))))
}

nsfg_report_line <- function(pair, r, res) {
  s <- res$stats
  ex <- vapply(names(res$explained), function(k) paste0(k, ": ", length(res$explained[[k]])), "")
  paste0(
    "- ", pair$stem, ": ", nrow(r$fw), " rows, ", ncol(r$fw), " | ", ncol(r$dta), " columns; ",
    format(s$values, big.mark = ","), " values; ", s$label_columns, " labelled columns (",
    s$label_codes, " codes), ", s$exact_label_columns, " differ exactly, ",
    length(s$case_only_columns), " only in case; variable labels differing (not compared): ",
    s$var_label_differ, "; .dta source: ",
    if (r$dta_from_sas) "the same SAS setup (make.py)" else "CDC's .dct and .do (make.py)",
    ", ", r$prov$writer, "; .dat md5 ", r$md5[["dat"]], "; explained: ",
    if (length(ex)) paste(ex, collapse = "; ") else "none",
    if (length(res$problems)) paste0("; PROBLEMS: ", length(res$problems)) else "")
}

nsfg_state <- new.env()

test_that("each NSFG file reads the same from its .dat and SAS setup as from its .dta", {
  env <- nsfg_env()
  skip_if(is.null(env), "NSFG_DIR, NSFG_SETUP_DIR, NSFG_STATA_DIR and NSFG_DTA_DIR are not all set")
  skip_if_not_installed("jsonlite")
  pin <- nsfg_counterpart()
  pairs <- nsfg_pairs()
  only <- strsplit(Sys.getenv("NSFG_PAIRS"), ",")[[1]]
  if (length(only)) pairs <- pairs[only]
  lines <- c(paste0("counterpart ", pin[["Package"]], " ", pin[["Repository"]], "@", pin[["Ref"]],
                    " (installed: ", pin[["Installed"]], "); datparser ", utils::packageVersion("datparser"),
                    " ", utils::packageDescription("datparser")$RemoteSha %|% "local",
                    "; dtaparser ", utils::packageVersion("dtaparser"), " ",
                    utils::packageDescription("dtaparser")$RemoteSha %|% "local"))
  tested <- 0
  for (pair in pairs) {
    r <- nsfg_read(pair, env)
    if (is.null(r)) {
      lines <- c(lines, paste0("- ", pair$stem, ": not tested (files not found)"))
      fail(paste0(pair$stem, ": files not found; name the pairs to test in NSFG_PAIRS"))
      next
    }
    tested <- tested + 1
    expect_equal(nrow(r$fw), pair$rows, label = paste(pair$stem, "rows"))
    res <- nsfg_compare(r$fw, r$dta, pair$keys, r$ev, r$floats, r$dta_from_sas)
    expect_equal(res$problems, character(), label = paste(pair$stem, "differences"))
    lines <- c(lines, nsfg_report_line(pair, r, res))
    for (k in names(res$explained)) {
      lines <- c(lines, paste0("    ", k, ": ", paste(utils::head(res$explained[[k]], 12), collapse = ", "),
                               if (length(res$explained[[k]]) > 12) ", ..."))
    }
    # An independent reader of the same .dta: haven.
    if (requireNamespace("haven", quietly = TRUE)) {
      h <- haven::read_dta(r$dta_path)
      for (v in names(r$dta)) {
        x <- unclass(r$dta[[v]])
        y <- unclass(h[[v]])
        attributes(x) <- NULL
        attributes(y) <- NULL
        if (is.numeric(x)) {
          x <- as.double(x)
          y <- as.double(y)
        }
        expect_identical(x, y, label = paste(pair$stem, v, "read_dta vs haven"))
        expect_identical(nsfg_labels(r$dta[[v]]), nsfg_labels(h[[v]]),
                         label = paste(pair$stem, v, "labels, read_dta vs haven"))
      }
    }
    if (pair$stem %in% c("2017_2019_FemPreg", "2002_FemPreg")) nsfg_state[[pair$stem]] <- r
  }
  lines <- c(lines, paste0("pairs tested: ", tested, " of ", length(pairs)))
  if (nzchar(Sys.getenv("NSFG_REPORT"))) writeLines(lines, Sys.getenv("NSFG_REPORT")) else message(paste(lines, collapse = "\n"))
  expect_gt(tested, 0)
})

# Deliberate substantive changes to the .dta side of real pairs must fail;
# a change of case in label text must not.
nsfg_mutations <- function(r) {
  fw <- r$fw
  d <- r$dta
  names(d) <- toupper(names(d))
  run <- function(d) nsfg_compare(fw, d, c("CASEID", "PREGORDR"), r$ev, r$floats, r$dta_from_sas)$problems
  labelled <- names(d)[vapply(d, function(x) length(nsfg_labels(x)) >= 2 && !is.character(x), TRUE)]
  numeric <- names(d)[vapply(d, function(x) !is.character(x) && any(!is.na(x)) && any(is.na(x)), TRUE)]
  numeric <- setdiff(numeric, c("CASEID", "PREGORDR"))
  v <- labelled[1]
  out <- list()
  m <- d
  i <- which(!is.na(m[[numeric[1]]]))[1]
  m[[numeric[1]]][i] <- unclass(m[[numeric[1]]])[i] + 1
  out$value <- run(m)
  m <- d
  i <- which(is.na(m[[numeric[1]]]))[1]
  m[[numeric[1]]][i] <- 1
  out$missing <- run(m)
  m <- d
  l <- attr(m[[v]], "labels", exact = TRUE)
  l[1:2] <- l[2:1]
  attr(m[[v]], "labels") <- l
  out$code_swap <- run(m)
  m <- d
  l <- attr(m[[v]], "labels", exact = TRUE)
  names(l)[1] <- paste0(names(l)[1], "x")
  attr(m[[v]], "labels") <- l
  out$label_text <- run(m)
  m <- d
  unseen <- function(w) {
    l <- as.numeric(attr(d[[w]], "labels", exact = TRUE))
    l[!l %in% unclass(d[[w]])]
  }
  w <- labelled[lengths(lapply(labelled, unseen)) > 0][1]
  l <- attr(m[[w]], "labels", exact = TRUE)
  attr(m[[w]], "labels") <- l[as.numeric(l) != unseen(w)[1]]
  out$unobserved_label <- run(m)
  m <- d
  i <- which(m$PREGORDR == 2)[1]
  m$PREGORDR[i] <- 3L
  out$key <- run(m)
  text <- names(d)[vapply(d, function(x) is.character(x) && any(grepl("[a-zA-Z]", x)), TRUE)]
  if (length(text)) {
    m <- d
    i <- grep("[a-zA-Z]", m[[text[1]]])[1]
    m[[text[1]]][i] <- chartr("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
                              "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz", m[[text[1]]][i])
    out$text_case <- run(m)
  }
  if (length(r$floats)) {
    f <- r$floats[1]
    m <- d
    i <- which(!is.na(m[[f]]))[1]
    m[[f]][i] <- unclass(m[[f]])[i] * 1.001
    out$float_column <- run(m)
  }
  m <- d
  l <- attr(m[[v]], "labels", exact = TRUE)
  names(l) <- toupper(names(l))
  attr(m[[v]], "labels") <- l
  l <- attr(m[[v]], "labels", exact = TRUE)
  names(l) <- tolower(names(l))
  attr(m[[v]], "labels") <- l
  out$case_only <- run(m)
  out
}

test_that("deliberate substantive changes to a real NSFG .dta fail, and case in label text does not", {
  skip_if(length(ls(nsfg_state)) == 0, "no NSFG pair with mutation tests was read")
  for (stem in ls(nsfg_state)) {
    out <- nsfg_mutations(nsfg_state[[stem]])
    for (k in setdiff(names(out), "case_only")) {
      expect_true(length(out[[k]]) > 0, label = paste(stem, k, "is detected"))
    }
    expect_equal(out$case_only, character(), label = paste(stem, "case-only label change"))
  }
})

# ---------------------------------------------------------------- synthetic

nsfg_toy <- function() {
  lab <- function(x, labels, label) structure(x, labels = labels, label = label)
  fw <- data.frame(CASEID = c(1L, 2L, 3L), PREGORDR = c(1L, 1L, 2L))
  fw$OUTCOME <- lab(c(1L, 2L, NA), c("LIVE BIRTH" = 1, "INDUCED ABORTION" = 2, "STILLBIRTH" = 3), "Outcome")
  fw$WGT <- c(1234.5678, 2.2, 3.3)
  fw$RACE <- lab(c(1L, 2L, 3L), c("ONE" = 1, "TWO" = 2), "Race")
  fw$TEXT <- c("Yes", "no", NA)
  d <- fw
  names(d) <- tolower(names(d))
  d$outcome <- lab(c(1L, 2L, NA), c("LIVE BIRTH" = 1, "INDUCED ABORTION" = 2, "stillbirth" = 3), "Outcome")
  d$wgt <- nsfg_float32(fw$WGT)
  d$race <- lab(c(1L, 2L, 3L), c("ONE" = 1, "TWO" = 2, "THREE" = 3), "Race")
  sas <- paste("PROC FORMAT; VALUE RACEF\n 1 = \"ONE\"\n 2 = \"TWO\"\n 3-5 = \"THREE OR MORE\";",
               "VALUE OUTF\n 1 = \"LIVE BIRTH\"\n 2 = \"INDUCED ABORTION\"\n 3 = \"STILLBIRTH\";",
               "DATA x; INFILE 'x'; INPUT CASEID 1-5 PREGORDR 6 OUTCOME 7 RACE 8 WGT 9-17 TEXT $ 18-20;",
               "FORMAT RACE RACEF. OUTCOME OUTF.;", sep = "\n")
  do <- "#delimit ;\nlabel define race\n 1 \"ONE\"\n 2 \"TWO\"\n 3 \"THREE\";\nlabel define outcome\n 1 \"LIVE BIRTH\"\n 2 \"INDUCED ABORTION\"\n 3 \"stillbirth\";\nlabel values race race;\nlabel values outcome outcome;\n"
  dct <- "_column(9) float wgt %9f \"Weight\""
  list(fw = fw, dta = d, ev = nsfg_evidence(sas, do, dct), floats = "WGT")
}

test_that("the comparison passes what the sources explain and case in label text", {
  t <- nsfg_toy()
  res <- nsfg_compare(t$fw, t$dta, c("CASEID", "PREGORDR"), t$ev, t$floats)
  expect_equal(res$problems, character())
  expect_equal(res$stats$case_only_columns, "OUTCOME")
  expect_equal(res$explained[["CDC's SAS and Stata programs label the code differently"]], "RACE 3")
  expect_match(res$explained[["float storage (single precision)"]], "^WGT")
})

test_that("the comparison fails on each substantive difference", {
  t <- nsfg_toy()
  run <- function(d, ev = t$ev, floats = t$floats) nsfg_compare(t$fw, d, c("CASEID", "PREGORDR"), ev, floats)$problems
  m <- t$dta; m$pregordr[3] <- 3L; expect_match(run(m), "key PREGORDR differs", all = FALSE)
  m <- t$dta; m$caseid[2] <- 1L; expect_match(run(m), "not unique in read_dta", all = FALSE)
  m <- t$dta; m$outcome[2] <- 3L; expect_match(run(m), "OUTCOME: values differ in 1 rows")
  m <- t$dta; m$outcome[3] <- 1L; expect_match(run(m), "OUTCOME: missing in different rows")
  m <- t$dta; m$text[1] <- "yes"; expect_match(run(m), "TEXT: values differ in 1 rows")
  m <- t$dta; m$text[3] <- ""; expect_match(run(m), "TEXT: missing in different rows")
  m <- t$dta; attr(m$outcome, "labels") <- c("LIVE BIRTH" = 2, "INDUCED ABORTION" = 1, "stillbirth" = 3)
  expect_match(run(m), "OUTCOME: label of 1 differs", all = FALSE)
  m <- t$dta; attr(m$outcome, "labels") <- c("LIVE BIRTH" = 1, "INDUCED ABORTION" = 2, "still birth" = 3)
  expect_match(run(m), "OUTCOME: label of 3 differs")
  # code 3 is never observed in RACE's data or OUTCOME's
  m <- t$dta; attr(m$outcome, "labels") <- c("LIVE BIRTH" = 1, "INDUCED ABORTION" = 2)
  expect_match(run(m), "OUTCOME: label of 3 differs: read_fixed_width \"STILLBIRTH\", read_dta none")
  m <- t$dta; attr(m$race, "labels") <- c("ONE" = 1, "TWO" = 2, "THREE" = 4)
  expect_match(run(m), "RACE: label of 4 differs", all = FALSE)
  m <- t$dta; m$wgt[1] <- m$wgt[1] + 0.01; expect_match(run(m), "WGT: values differ in 1 rows")
  expect_match(run(t$dta, floats = character()), "WGT: values differ in 3 rows")
  # without the .do, the SAS range alone does not explain RACE's code 3
  expect_match(run(t$dta, ev = nsfg_evidence(paste(t$ev$statements, collapse = ";"))), "RACE: label of 3 differs")
  # a FORMAT that names a VALUE block the setup does not define explains nothing
  ev <- t$ev; ev$value_blocks$RACEF <- NULL
  expect_match(run(t$dta, ev = ev), "RACE: label of 3 differs")
  m <- t$dta; m$extra <- 1; expect_match(run(m), "EXTRA: only in read_dta")
  m <- t$dta; m$text <- NULL; expect_match(run(m), "TEXT: only in read_fixed_width")
  m <- t$dta; m$wgt <- as.character(m$wgt); expect_match(run(m), "WGT: read_fixed_width gives numeric, read_dta character")
  m <- t$dta[1:2, ]; expect_match(run(m), "rows: read_fixed_width 3, read_dta 2")
})

test_that("SAS data-step evidence explains only what the setup says", {
  dat <- tempfile()
  writeLines(c("00001 OOO0", "00002 12  ", "00003 34  "), dat)
  fw <- data.frame(INT_ID = 1:3, TEMP = c("0000", "12", "34"), H_AMT = c(0, 12, 34))
  d <- data.frame(INT_ID = 1:3, TEMP = c("OOO0", "12", "34"))
  sas <- "DATA x; INFILE 'x'; INPUT INT_ID 1-5 TEMP $ 7-10;\nif int_id=1 then TEMP='0000';\nH_AMT=input(TEMP, 4.);\nRUN;"
  ev <- nsfg_evidence(sas)
  ev$dat <- dat
  res <- nsfg_compare(fw, d, "INT_ID", ev, dta_from_sas = TRUE)
  expect_equal(res$problems, character())
  expect_setequal(names(res$explained), c("SAS data step derives it", "SAS data step corrects it"))
  d2 <- d; d2$TEMP[2] <- "13"
  expect_match(nsfg_compare(fw, d2, "INT_ID", ev, dta_from_sas = TRUE)$problems, "TEMP: values differ in 1 rows")
  # the corrected row must hold the .dat's own text in the .dta
  d3 <- d; d3$TEMP[1] <- "corrupted"
  expect_match(nsfg_compare(fw, d3, "INT_ID", ev, dta_from_sas = TRUE)$problems, "TEMP: values differ in 1 rows")
  # a field position named only outside INPUT gives no raw text
  ev3 <- nsfg_evidence("DATA x; INFILE 'x'; INPUT INT_ID 1-5 TEMP $;\n* TEMP $ 7-10;\nif int_id=1 then TEMP='0000';")
  ev3$dat <- dat
  expect_match(nsfg_compare(fw[1:2], d, "INT_ID", ev3, dta_from_sas = TRUE)$problems, "TEMP: values differ in 1 rows")
  # a position inside a comment in INPUT is not the field's
  ev4 <- nsfg_evidence("DATA x; INFILE 'x'; INPUT INT_ID 1-5 /* TEMP $ 7-10 */ TEMP $ 12-15;\nif int_id=1 then TEMP='0000';")
  ev4$dat <- dat
  expect_match(nsfg_compare(fw[1:2], d, "INT_ID", ev4, dta_from_sas = TRUE)$problems, "TEMP: values differ in 1 rows")
  # a correction whose id is missing reports, rather than stops
  fw6 <- fw; fw6$INT_ID[1] <- NA
  expect_true(length(nsfg_compare(fw6, d, "INT_ID", ev, dta_from_sas = TRUE)$problems) > 0)
  # a column INPUT reads is not excused by a later assignment
  ev2 <- nsfg_evidence(paste(sas, "\nTEMP=TEMP;"))
  ev2$dat <- dat
  d4 <- d; d4$TEMP <- NULL
  expect_match(nsfg_compare(fw, d4, "INT_ID", ev2, dta_from_sas = TRUE)$problems, "TEMP: only in read_fixed_width")
  # a record-type field read with INPUT ... @;
  fw5 <- data.frame(REC_TYPE = 1L, INT_ID = 1:3)
  ev5 <- nsfg_evidence("DATA x; INPUT REC_TYPE 6 @; IF REC_TYPE > 4 THEN DELETE; ELSE INPUT INT_ID 1-5;")
  expect_equal(nsfg_compare(fw5, data.frame(INT_ID = 1:3), "INT_ID", ev5, dta_from_sas = TRUE)$explained,
               list("SAS record-type field" = "REC_TYPE"))
  # not when the .dta comes from CDC's Stata programs
  expect_true(length(nsfg_compare(fw, d, "INT_ID", ev, dta_from_sas = FALSE)$problems) == 2)
})

test_that("names that differ only in case fail", {
  fw <- data.frame(ID = 1:2, X = 1:2)
  d <- data.frame(id = 1:2, x = 1:2, X = 3:4)
  expect_match(nsfg_compare(fw, d, "ID")$problems, "read_dta has names that differ only in case: X", all = FALSE)
})

test_that("evidence entries are whole lines, and the last one for a code counts", {
  # two entries on a line: the block gives no evidence either way
  expect_false(nsfg_block_says("\n 1 \"one\" 2 \"two\"", "2", NA, sas = FALSE))
  expect_false(nsfg_block_says("\n 1 \"one\" 2 \"two\"", "1", "one\" 2 \"two", sas = FALSE))
  expect_true(nsfg_block_says("\n 1 \"old\"\n 1 \"new\", modify", "1", "new", sas = FALSE))
  expect_false(nsfg_block_says("\n 1 = \"one\"2 = \"two\"", "2", NA, sas = TRUE))
  expect_false(nsfg_block_says("\n 1 = \"one'", "1", "one", sas = TRUE))
  expect_false(nsfg_block_says("\n 1 = \"text 99 'wrong' 100 'still'\"", "99", "wrong", sas = TRUE))
  expect_true(nsfg_block_says("\n 1 \"old\"\n 1 \"new\"", "1", "new", sas = FALSE))
  expect_false(nsfg_block_says("\n 1 \"old\"\n 1 \"new\"", "1", "old", sas = FALSE))
})

test_that("a malformed SAS label is allowed only where read_fixed_width warned about it", {
  lab <- function(l) structure(c(1L, 2L), labels = l)
  fw <- data.frame(ID = 1:2)
  fw$M <- lab(stats::setNames(c(1, 20), c("PILL", "")))
  d <- data.frame(ID = 1:2)
  d$M <- lab(stats::setNames(c(1, 20, 21), c("PILL", "\"MORNING AFTER\" PILLS", "OTHER")))
  sas <- "PROC FORMAT; VALUE MF\n 1 = \"PILL\"\n 20 = \"\"MORNING AFTER\" PILLS\"\n 21 = \"OTHER\"\n ;\nFORMAT M MF.;"
  do <- "#delimit ;\nlabel define m\n 1 \"PILL\"\n 20 \"\"MORNING AFTER\" PILLS\"\n 21 \"OTHER\";\n#delimit cr\nlabel values m m\n"
  ev <- nsfg_evidence(sas, do)
  # The "" that opens code 20's SAS label is not an entry for "".
  expect_false(nsfg_block_says(ev$value_blocks[["MF"]], "20", "", sas = TRUE))
  expect_true(nsfg_block_says(ev$value_blocks[["MF"]], "21", "OTHER", sas = TRUE))
  res <- nsfg_compare(fw, d, "ID", ev)
  expect_match(res$problems, "M: label of 20 differs", all = FALSE)
  expect_match(res$problems, "M: label of 21 differs", all = FALSE)
  ev$fw_warnings <- "file 1 line 1: VALUE MF: skipped the label of MORNINGAFTER' PILLS'21: Stata labels only whole numbers and .a to .z"
  res <- nsfg_compare(fw, d, "ID", ev)
  expect_equal(res$problems, character())
  expect_setequal(res$explained[["malformed SAS label, which read_fixed_width warned about"]], c("M 20", "M 21"))
  # The fixed-width side must be exactly what the warning explains.
  fw2 <- fw; attr(fw2$M, "labels") <- stats::setNames(c(1, 20), c("PILL", "MORNING"))
  expect_match(nsfg_compare(fw2, d, "ID", ev)$problems, "M: label of 20 differs")
  fw3 <- fw; attr(fw3$M, "labels") <- stats::setNames(c(1, 20, 21), c("PILL", "", "INVENTED"))
  expect_match(nsfg_compare(fw3, d, "ID", ev)$problems, "M: label of 21 differs")
  # The .dta side must still match the .do.
  d2 <- d
  attr(d2$M, "labels") <- stats::setNames(c(1, 20, 21), c("PILL", "\"MORNING AFTER\" PILLS", "OTHERS"))
  expect_match(nsfg_compare(fw, d2, "ID", ev)$problems, "M: label of 21 differs")
})
