cmake_minimum_required(VERSION 4.1)
project(target_events_libraries C)
add_library(stat STATIC stat.c)
add_library(shared SHARED shared.c)
add_library(module MODULE module.c)
foreach(t IN ITEMS stat shared module)
  add_custom_command(TARGET ${t} POST_BUILD
    COMMAND ${CMAKE_COMMAND} -DLOG=events-${t}.log -DSTAGE=${t} -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
    BYPRODUCTS events-${t}.log ${t}.stamp
    WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
    VERBATIM)
endforeach()
