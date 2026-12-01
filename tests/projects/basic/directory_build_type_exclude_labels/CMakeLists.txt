cmake_minimum_required(VERSION 3.20)
project(DirectoryBuildTypeExcludeLabels C)
# EXCLUDE_FROM_ALL genexes and Labels.json source lists are evaluated in
# the configuration of the directory's local generator
# (cmGlobalCommonGenerator::ComputeDirectoryTargets, cmGlobalGenerator::
# IsExcluded, WriteSummary), a subdirectory's own CMAKE_BUILD_TYPE here.
add_library(base STATIC base.c)
add_subdirectory(sub)
