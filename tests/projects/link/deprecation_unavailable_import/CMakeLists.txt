cmake_minimum_required(VERSION 4.1)
project(UnavailableImport C)
add_library(dep STATIC main.c)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")
add_library(unavailable STATIC IMPORTED)
# GetImportLinkInterface cannot expand this interface without an import
# location for the requested configuration.
target_link_libraries(unavailable INTERFACE dep)
add_executable(app main.c)
target_link_libraries(app PRIVATE unavailable)
