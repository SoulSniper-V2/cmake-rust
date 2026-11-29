cmake_minimum_required(VERSION 4.1)
project(working_directory_genex NONE)
file(MAKE_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/wd)
add_custom_command(OUTPUT wdout.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt ../wdout.txt
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/input.txt
  WORKING_DIRECTORY $<1:${CMAKE_CURRENT_BINARY_DIR}/wd>
  VERBATIM)
add_custom_target(wd ALL DEPENDS wdout.txt)
