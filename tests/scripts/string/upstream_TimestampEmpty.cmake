# Adapted from Kitware CMake 4.1.0 Tests/RunCMake/string/TimestampEmpty.cmake
# (BSD-3-Clause, Kitware Inc.) - differential coverage of upstream test content.
# An empty SOURCE_DATE_EPOCH falls back to the current time.  The oracle and
# the candidate run one after the other, so the format stops at the day
# (upstream prints seconds, which differ whenever the runs straddle a second).
set(ENV{SOURCE_DATE_EPOCH} "")
string(TIMESTAMP RESULT "%Y-%m-%d" UTC)
message("RESULT=${RESULT}")
