cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
file(GENERATE OUTPUT clang-$<CONFIG>.txt TARGET app CONTENT "v=$<COMPILE_LANGUAGE> c=$<COMPILE_LANGUAGE:C> cxx=$<COMPILE_LANGUAGE:CXX>
")
