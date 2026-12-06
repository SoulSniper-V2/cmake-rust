cmake_minimum_required(VERSION 4.1)
project(SourceDiagnosticOrder C)
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")
# GetSourceFilePaths evaluates SOURCES before the implementation used by
# AddInterfaceEntries, preserving the order of errors and link warnings.
add_executable(app main.c "$<UNRECOGNIZED>")
target_link_libraries(app PRIVATE dep)
