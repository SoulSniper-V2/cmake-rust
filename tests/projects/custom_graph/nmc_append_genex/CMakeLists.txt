cmake_minimum_required(VERSION 4.1)
project(nmc_append_genex NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_custom_command(OUTPUT app-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -DIN=${CMAKE_CURRENT_SOURCE_DIR}/input.txt -DOUT=app-$<CONFIG>.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/copy.cmake
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT app-$<CONFIG>.txt APPEND
  COMMAND ${CMAKE_COMMAND} -DIN=${CMAKE_CURRENT_SOURCE_DIR}/extra.txt -DOUT=app-$<CONFIG>.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/append.cmake
  DEPENDS extra.txt)
add_custom_command(OUTPUT app-Release.txt APPEND
  COMMAND ${CMAKE_COMMAND} -DIN=${CMAKE_CURRENT_SOURCE_DIR}/release.txt -DOUT=app-$<CONFIG>.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/append.cmake
  DEPENDS release.txt)
add_custom_target(drive ALL DEPENDS app-$<CONFIG>.txt)
