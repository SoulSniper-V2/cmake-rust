cmake_minimum_required(VERSION 4.1)
project(x C CXX)
add_compile_options("$<$<COMPILE_LANGUAGE:C>:-DDIR_C>" "$<$<COMPILE_LANGUAGE:CXX>:-DDIR_CXX>")
add_executable(app main.c other.cxx)
