cmake_minimum_required(VERSION 4.1)
project(watcom_quoting C)
# Watcom uses a distinct two-level quote form for target paths and escapes
# make-tool '#' and '$' characters differently from shell quoting.  The
# generated build is expected to fail inside wmake because makefile target
# names containing spaces are not representable here; projdiff compares that
# oracle behavior exactly rather than treating the failure as success.
add_executable(app main.c)
set_target_properties(app PROPERTIES OUTPUT_NAME "out app#x\$1")
add_custom_command(OUTPUT "gen file#x\$1.txt"
  COMMAND ${CMAKE_COMMAND} -E touch "gen file#x\$1.txt"
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(gen ALL DEPENDS "gen file#x\$1.txt")
