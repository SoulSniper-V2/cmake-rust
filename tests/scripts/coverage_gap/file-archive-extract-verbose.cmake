file(WRITE in/a.txt "alpha\n")
file(ARCHIVE_CREATE OUTPUT sample.tar PATHS in FORMAT gnutar MTIME "2020-01-01 00:00:00 UTC")
file(ARCHIVE_EXTRACT INPUT sample.tar DESTINATION out VERBOSE)
message("extracted")
