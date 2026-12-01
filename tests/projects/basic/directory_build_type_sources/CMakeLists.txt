cmake_minimum_required(VERSION 3.28)
# Per-directory configurations for the "No SOURCES given" check
# (GetAllConfigSources), the linker language check, directory
# ADDITIONAL_CLEAN_FILES and config-conditional OBJECT library links.
project(DirBT2 C Fortran)
add_library(top OBJECT a.c)
add_subdirectory(sub)
add_subdirectory(sub2)
