cmake_minimum_required(VERSION 3.20)
project(GenexArtifactNames C)
add_library(static STATIC lib.c)
add_library(shared SHARED lib.c)
set_target_properties(static PROPERTIES OUTPUT_NAME statout PREFIX pre_ SUFFIX .sfx)
set_target_properties(shared PROPERTIES OUTPUT_NAME shareout PREFIX psh_ SUFFIX .shs)
add_custom_target(dump ALL COMMAND "${CMAKE_COMMAND}" -E echo
  "$<TARGET_FILE_BASE_NAME:static>" "$<TARGET_LINKER_FILE_BASE_NAME:static>"
  "$<TARGET_FILE_PREFIX:static>" "$<TARGET_FILE_SUFFIX:static>"
  "$<TARGET_LINKER_FILE_PREFIX:static>" "$<TARGET_LINKER_FILE_SUFFIX:static>"
  "$<TARGET_FILE_BASE_NAME:shared>" "$<TARGET_LINKER_FILE_BASE_NAME:shared>"
  "$<TARGET_FILE_PREFIX:shared>" "$<TARGET_FILE_SUFFIX:shared>"
  "$<TARGET_LINKER_FILE_PREFIX:shared>" "$<TARGET_LINKER_FILE_SUFFIX:shared>")
