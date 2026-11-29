cmake_minimum_required(VERSION 4.1)
project(custom_clean_behavior NONE)
add_custom_command(OUTPUT generated.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt generated.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt bp.txt
  DEPENDS input.txt
  BYPRODUCTS bp.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(driver ALL DEPENDS generated.txt)
set_property(TARGET driver PROPERTY ADDITIONAL_CLEAN_FILES extra.txt)
set_property(DIRECTORY PROPERTY ADDITIONAL_CLEAN_FILES dir-extra.txt)
file(WRITE ${CMAKE_CURRENT_BINARY_DIR}/extra.txt extra)
file(WRITE ${CMAKE_CURRENT_BINARY_DIR}/dir-extra.txt dir)
