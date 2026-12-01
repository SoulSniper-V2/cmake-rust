cmake_minimum_required(VERSION 3.28)
project(ISP C ISPC)
# The Makefile generator writes includes_ISPC.rsp in the RESPONSE output
# format: paths with hyphens are quoted (Shell_Flag_IsResponse).  The
# ISPC source exists only in the Debug subdirectory's configuration.
set(CMAKE_BUILD_TYPE Release)
add_subdirectory(sub)
