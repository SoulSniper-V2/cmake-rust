cmake_minimum_required(VERSION 4.1)
project(nmc_depfile_config NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
cmake_policy(SET CMP0116 NEW)
add_custom_command(OUTPUT depout-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=depout-$<CONFIG>.txt -DDEPFILE=depout-$<CONFIG>.d -DDEP=${CMAKE_CURRENT_SOURCE_DIR}/hidden.dep -DMARK=$<CONFIG> -P ${CMAKE_CURRENT_SOURCE_DIR}/write_depfile.cmake
  DEPFILE depout-$<CONFIG>.d
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(drive ALL DEPENDS depout-$<CONFIG>.txt)
