cmake_minimum_required(VERSION 4.1)
project(nmc_cross_unique NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_custom_command(OUTPUT out-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=out-$<CONFIG>.txt -DMARK=$<CONFIG> -P ${CMAKE_CURRENT_SOURCE_DIR}/write_marker.cmake
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(drive ALL DEPENDS out-$<CONFIG>.txt)
