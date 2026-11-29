cmake_minimum_required(VERSION 4.1)
project(nmc_cross_nonunique NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_custom_command(OUTPUT $<1:out.txt>
  COMMAND ${CMAKE_COMMAND} -DOUT=out.txt -DMARK=$<CONFIG> -P ${CMAKE_CURRENT_SOURCE_DIR}/write_marker.cmake
  COMMAND ${CMAKE_COMMAND} -E touch bp.txt
  DEPENDS input.txt
  BYPRODUCTS $<1:bp.txt>
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(drive ALL DEPENDS out.txt)
