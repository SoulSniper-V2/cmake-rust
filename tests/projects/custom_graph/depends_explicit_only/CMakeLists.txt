cmake_minimum_required(VERSION 4.1)
project(depends_explicit_only C)
add_library(dep STATIC dep.c)
add_custom_command(OUTPUT normal.h
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/normal.in normal.h
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/normal.in
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT explicit.h
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/explicit.in explicit.h
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/explicit.in
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  DEPENDS_EXPLICIT_ONLY VERBATIM)
add_executable(app main.c normal.h explicit.h)
target_link_libraries(app PRIVATE dep)
