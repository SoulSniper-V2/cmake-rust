cmake_minimum_required(VERSION 4.1)
project(nmc_command_output_config NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_custom_command(OUTPUT modes-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=modes-$<CONFIG>.txt "-DMARK=out=$<OUTPUT_CONFIG:$<CONFIG>>;cmd=$<COMMAND_CONFIG:$<CONFIG>>" -P ${CMAKE_CURRENT_SOURCE_DIR}/write_marker.cmake
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(drive ALL DEPENDS modes-$<CONFIG>.txt)
