cmake_minimum_required(VERSION 3.20)
project(deprecation_fileapi_archive_link C CXX)
# The File API's DumpLinkCommandFragments calls GetTargetFlags, which
# computes GetLinkInformation(config) first for every target kind, static
# libraries included; for the top configuration "" that is a new
# computation for the Debug-configured archive.
add_subdirectory(sub2)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/t1_gen.c
  BYPRODUCTS t1_side.txt VERBATIM)
add_library(t1 OBJECT t1.cpp ${CMAKE_CURRENT_BINARY_DIR}/t1_gen.c)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/t3_gen.c
  BYPRODUCTS t3_side.txt VERBATIM)
set_property(TARGET t1 PROPERTY DEPRECATION "t1 is old")
