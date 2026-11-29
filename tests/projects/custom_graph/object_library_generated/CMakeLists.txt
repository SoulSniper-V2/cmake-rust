cmake_minimum_required(VERSION 4.1)
project(object_library_generated C)
add_custom_command(OUTPUT generated.c
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/generated.in generated.c
  DEPENDS generated.in
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_library(obj OBJECT generated.c)
add_executable(one one.c $<TARGET_OBJECTS:obj>)
add_executable(two two.c $<TARGET_OBJECTS:obj>)
