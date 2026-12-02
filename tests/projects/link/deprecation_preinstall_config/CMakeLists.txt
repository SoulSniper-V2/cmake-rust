cmake_minimum_required(VERSION 3.20)
project(deprecation_preinstall_config C CXX)
# The Makefile2 preinstall rules ask NeedRelinkBeforeInstall with the
# directory's own configuration (lg->GetConfigName()), whose linker
# language closure was already computed for that configuration.
add_subdirectory(first)
add_subdirectory(second)
add_library(old INTERFACE)
set_property(TARGET old PROPERTY DEPRECATION "old is old")
