cmake_minimum_required(VERSION 4.1)
project(depfile_output_overlap NONE)
cmake_policy(SET CMP0116 NEW)
add_custom_command(OUTPUT out.txt out.d
  COMMAND ${CMAKE_COMMAND} -DOUT=out.txt -DDEPFILE=out.d -DDEP=${CMAKE_CURRENT_SOURCE_DIR}/hidden.dep -DMARK=overlap -P ${CMAKE_CURRENT_SOURCE_DIR}/write_depfile.cmake
  DEPFILE out.d
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/hidden.dep
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(driver ALL DEPENDS out.txt)
