cmake_minimum_required(VERSION 3.20)
project(GenexImportLinux C)
add_library(shared SHARED lib.c)
add_custom_target(dump ALL COMMAND "${CMAKE_COMMAND}" -E echo
  "$<TARGET_IMPORT_FILE:shared>" "$<TARGET_IMPORT_FILE_PREFIX:shared>"
  "$<TARGET_IMPORT_FILE_SUFFIX:shared>" "$<TARGET_IMPORT_FILE_DIR:shared>")
