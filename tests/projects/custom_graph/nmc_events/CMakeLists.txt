cmake_minimum_required(VERSION 4.1)
project(nmc_events C)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_executable(app main.c)
add_custom_command(TARGET app PRE_LINK
  COMMAND ${CMAKE_COMMAND} -DLOG=events-$<CONFIG>.log -DSTAGE=pre-$<CONFIG> -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
  BYPRODUCTS pre-$<CONFIG>.stamp
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(TARGET app POST_BUILD
  COMMAND ${CMAKE_COMMAND} -DLOG=events-$<CONFIG>.log "-DSTAGE=post-$<CONFIG>;file=$<TARGET_FILE:app>" -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
  BYPRODUCTS events-$<CONFIG>.log post-$<CONFIG>.stamp
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
