cmake_policy(SET CMP0153 NEW)
exec_program(${CMAKE_COMMAND} ARGS -E echo legacy OUTPUT_VARIABLE out)
message("out=<${out}>")
