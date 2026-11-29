cmake_minimum_required(VERSION 4.1)
project(implicit_DEPENDS_make C)
add_custom_command(OUTPUT implicit.h
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/template.h implicit.h
  IMPLICIT_DEPENDS C ${CMAKE_CURRENT_SOURCE_DIR}/scan.c
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(implicit ALL DEPENDS implicit.h)
