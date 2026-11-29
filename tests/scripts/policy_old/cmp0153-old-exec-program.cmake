cmake_policy(SET CMP0153 OLD)
exec_program(${CMAKE_COMMAND} ARGS -E echo legacy OUTPUT_VARIABLE out)
message("out=<${out}>")
