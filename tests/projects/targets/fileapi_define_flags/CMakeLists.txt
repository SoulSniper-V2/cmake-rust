cmake_minimum_required(VERSION 3.20)
project(FileApiDefineFlags C)
# add_definitions() arguments that are not -D definitions land in
# cmMakefile::DefineFlags, which GetTargetCompileFlags appends to the
# first compile command fragment the File API reports.
add_definitions(-Wall -DKEPT_AS_DEFINE -UNDEBUG)
add_library(lib STATIC a.c)
set_property(TARGET lib PROPERTY POSITION_INDEPENDENT_CODE ON)
target_compile_options(lib PRIVATE -Wextra)
add_subdirectory(sub)
