cmake_minimum_required(VERSION 4.1)
project(append_output_chain NONE)
add_custom_command(OUTPUT stamped.txt
  COMMAND ${CMAKE_COMMAND} -DIN=${CMAKE_CURRENT_SOURCE_DIR}/input.txt -DOUT=stamped.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/copy.cmake
  MAIN_DEPENDENCY input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT stamped.txt APPEND
  COMMAND ${CMAKE_COMMAND} -DIN=${CMAKE_CURRENT_SOURCE_DIR}/extra.txt -DOUT=stamped.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/append.cmake
  DEPENDS extra.txt)
add_custom_command(OUTPUT final.stamp
  COMMAND ${CMAKE_COMMAND} -E copy stamped.txt final.stamp
  DEPENDS stamped.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(final ALL DEPENDS final.stamp)
