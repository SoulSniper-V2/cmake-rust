cmake_minimum_required(VERSION 3.20)
project(Cmp0119NEW C)
cmake_policy(SET CMP0119 NEW)
file(WRITE ${CMAKE_CURRENT_SOURCE_DIR}/x.weird "int x(void) { return 0; }
")
set_source_files_properties(x.weird PROPERTIES LANGUAGE C)
add_library(lib STATIC x.weird)
