cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
file(GENERATE OUTPUT bad-$<CONFIG>.txt TARGET app CONTENT "$<COMPILE_LANG_AND_ID:C,GNU>
")
