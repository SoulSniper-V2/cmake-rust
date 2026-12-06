cmake_minimum_required(VERSION 4.1)
project(watcom_pch C CXX)
# OpenWatcom has no PCH object file path; WriteObjectRuleFiles still emits
# the unconditional GetPchFile dependency line for non-PCH sources.
add_executable(app main.cpp side.c)
target_precompile_headers(app PRIVATE pch.h)
