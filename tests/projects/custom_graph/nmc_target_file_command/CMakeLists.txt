cmake_minimum_required(VERSION 4.1)
project(nmc_target_file_command C)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_executable(writer writer.c)
add_custom_command(OUTPUT direct-$<CONFIG>.txt
  COMMAND $<TARGET_FILE:writer> direct-$<CONFIG>.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT wrapped-$<CONFIG>.txt
  # Running $<OUTPUT_CONFIG:$<TARGET_FILE:writer>> itself races the tool's
  # link in a cross-config build: Kitware CMake 4.1.0 makes the
  # cross-config edge depend on the command-config tool only.  Reference
  # the output-config tool path without executing it.
  COMMAND ${CMAKE_COMMAND} -E echo $<OUTPUT_CONFIG:$<TARGET_FILE:writer>>
  COMMAND $<TARGET_FILE:writer> wrapped-$<CONFIG>.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(drive ALL DEPENDS direct-$<CONFIG>.txt wrapped-$<CONFIG>.txt)
