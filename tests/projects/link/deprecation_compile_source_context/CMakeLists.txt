cmake_minimum_required(VERSION 4.1)
project(CompileSourceContext C)
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")
# AddInterfaceEntries carries the compile implementation's configuration
# sensitivity even when the dependency contributes no INTERFACE_SOURCES.
add_library(objects OBJECT obj.c)
target_link_libraries(objects PRIVATE "$<$<CONFIG:Release>:dep>")
