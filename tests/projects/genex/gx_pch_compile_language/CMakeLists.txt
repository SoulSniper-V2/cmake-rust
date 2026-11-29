cmake_minimum_required(VERSION 4.1)
project(x C CXX)
add_executable(app main.c other.cxx)
target_precompile_headers(app PRIVATE "$<$<COMPILE_LANGUAGE:C>:${CMAKE_CURRENT_SOURCE_DIR}/c.h>" "$<$<COMPILE_LANGUAGE:CXX>:${CMAKE_CURRENT_SOURCE_DIR}/cxx.h>")
