cmake_minimum_required(VERSION 3.20)
project(deprecation_all_config_sources C CXX)
# cmGlobalGenerator::CheckTargetsForMissingSources asks each compilable
# target for GetAllConfigSources, which computes the sources of every
# configuration (not only up to the first one with sources), one target at
# a time.  Here the sources of these targets are no longer cached by then,
# so each configuration recomputes, and diagnoses, the link
# implementation; the per-target order shows under Ninja Multi-Config.
add_subdirectory(consumer)
add_subdirectory(library)
add_library(dep SHARED dep.cpp)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
