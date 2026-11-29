cmake_minimum_required(VERSION 4.1)
project(target_path_collision C)
add_subdirectory(tooldir)
add_custom_command(OUTPUT collision.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/payload.txt collision.txt
  DEPENDS tool ${CMAKE_CURRENT_SOURCE_DIR}/tool $<TARGET_FILE:tool>
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(collision ALL DEPENDS collision.txt)
