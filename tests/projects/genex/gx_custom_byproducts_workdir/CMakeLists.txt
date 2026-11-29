cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(helper main.c)
add_custom_command(OUTPUT ${CMAKE_BINARY_DIR}/main-$<CONFIG>.out BYPRODUCTS ${CMAKE_BINARY_DIR}/extra-$<CONFIG>.out
 COMMAND ${CMAKE_COMMAND} -E echo main > ${CMAKE_BINARY_DIR}/main-$<CONFIG>.out
 COMMAND ${CMAKE_COMMAND} -E echo extra > ${CMAKE_BINARY_DIR}/extra-$<CONFIG>.out
 WORKING_DIRECTORY $<TARGET_FILE_DIR:helper> DEPENDS helper VERBATIM)
add_custom_target(gen ALL DEPENDS ${CMAKE_BINARY_DIR}/main-$<CONFIG>.out)
