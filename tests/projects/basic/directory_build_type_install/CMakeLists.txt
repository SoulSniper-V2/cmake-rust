cmake_minimum_required(VERSION 3.28)
project(DirBT3 C)
# A Debug subdirectory under a MinSizeRel top directory: install(EXPORT)
# configuration files, $<CONFIG> install destinations and code, test
# CONFIGURATIONS and properties, and post-build commands, built and tested.
set(CMAKE_BUILD_TYPE MinSizeRel)
enable_testing()
add_subdirectory(sub)
add_library(t STATIC a.c)
install(TARGETS t EXPORT texp ARCHIVE DESTINATION lib/$<CONFIG>)
install(EXPORT texp DESTINATION cmake)
