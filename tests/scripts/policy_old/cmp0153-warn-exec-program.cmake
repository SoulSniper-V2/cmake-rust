cmake_policy(VERSION 3.27)
exec_program(${CMAKE_COMMAND} ARGS -E echo legacy OUTPUT_VARIABLE out)
message("out=<${out}>")
