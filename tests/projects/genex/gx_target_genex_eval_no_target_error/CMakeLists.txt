cmake_minimum_required(VERSION 4.1)
project(x C)
add_custom_target(bad COMMAND ${CMAKE_COMMAND} -E echo "$<TARGET_GENEX_EVAL:no_such_target,x>")
