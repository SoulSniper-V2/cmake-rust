cmake_minimum_required(VERSION 3.20)
project(GenexLinkerLibrary C)
add_library(static STATIC lib.c)
add_library(shared SHARED lib.c)
add_custom_target(dump ALL COMMAND "${CMAKE_COMMAND}" -E echo
  "$<TARGET_LINKER_LIBRARY_FILE:static>" "$<TARGET_LINKER_LIBRARY_FILE_BASE_NAME:static>"
  "$<TARGET_LINKER_LIBRARY_FILE_PREFIX:static>" "$<TARGET_LINKER_LIBRARY_FILE_SUFFIX:static>"
  "$<TARGET_LINKER_LIBRARY_FILE_DIR:static>" "$<TARGET_LINKER_LIBRARY_FILE:shared>"
  "$<TARGET_LINKER_LIBRARY_FILE_BASE_NAME:shared>" "$<TARGET_LINKER_LIBRARY_FILE_PREFIX:shared>"
  "$<TARGET_LINKER_LIBRARY_FILE_SUFFIX:shared>" "$<TARGET_LINKER_LIBRARY_FILE_DIR:shared>")
