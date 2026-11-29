cmake_minimum_required(VERSION 3.20)
project(GenexArtifactDirs C)
add_library(static STATIC lib.c)
add_library(shared SHARED lib.c)
set_target_properties(static PROPERTIES ARCHIVE_OUTPUT_DIRECTORY static-out)
set_target_properties(shared PROPERTIES LIBRARY_OUTPUT_DIRECTORY shared-out)
add_custom_target(dump ALL COMMAND "${CMAKE_COMMAND}" -E echo
  "$<TARGET_FILE_DIR:static>" "$<TARGET_LINKER_FILE_DIR:static>"
  "$<TARGET_FILE_DIR:shared>" "$<TARGET_LINKER_FILE_DIR:shared>"
  "$<TARGET_SONAME_FILE_DIR:shared>")
