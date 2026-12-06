cmake_minimum_required(VERSION 4.1)
project(MissingSourceDiagnosticOrder C)
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")
# GetSourceFilePaths resolves the direct source paths before it evaluates
# the target's link interface sources.
add_executable(app missing.c)
target_link_libraries(app PRIVATE dep)
