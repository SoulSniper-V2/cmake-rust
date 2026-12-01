cmake_minimum_required(VERSION 3.28)
project(HeaderSetVerificationTargets C)
# The *_verify_interface_header_sets and all_verify_interface_header_sets
# targets are created at generate time by cmMakefile::AddLibrary and
# AddNewUtilityTarget: their properties are initialized from the
# directory's final variables (EXPORT_COMPILE_COMMANDS, the directory's
# link_libraries()), they carry the directory's file-scope backtrace, and
# the aggregate only adds plain utilities.
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
add_subdirectory(sub)
