cmake_minimum_required(VERSION 4.1)
project(codegen_target NONE)
add_custom_command(OUTPUT generated.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt generated.txt
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM CODEGEN)
