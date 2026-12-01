cmake_minimum_required(VERSION 3.28)
# A subdirectory with its own CMAKE_BUILD_TYPE: unity sources, precompiled
# headers, export() configurations, genex custom command outputs, header
# set verification and the folder targets use that directory's
# configuration (cmMakefile::GetGeneratorConfigs of the target's or the
# calling directory).
project(DirBT C CXX)
set(CMAKE_BUILD_TYPE Release)
add_library(top STATIC a.c $<$<CONFIG:Debug>:dbg.c>)
target_include_directories(top SYSTEM PUBLIC $<$<CONFIG:Debug>:${CMAKE_SOURCE_DIR}/inc_dbg>)
add_subdirectory(sub)
export(TARGETS top FILE top-targets.cmake)
