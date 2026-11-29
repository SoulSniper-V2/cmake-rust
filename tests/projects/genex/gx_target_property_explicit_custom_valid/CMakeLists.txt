cmake_minimum_required(VERSION 4.1)
project(x C)
add_library(dep STATIC lib.c)
set_property(TARGET dep PROPERTY CUSTOM_P dep-value)
add_custom_target(show COMMAND ${CMAKE_COMMAND} -E echo "$<TARGET_PROPERTY:dep,CUSTOM_P>")
file(GENERATE OUTPUT tp-$<CONFIG>.txt CONTENT "$<TARGET_PROPERTY:dep,CUSTOM_P>|$<TARGET_PROPERTY:dep,TYPE>
")
