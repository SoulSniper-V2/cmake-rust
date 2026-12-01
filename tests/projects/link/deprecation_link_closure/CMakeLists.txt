cmake_minimum_required(VERSION 3.20)
project(deprecation_link_closure C)
# cmTargetCollectLinkLanguages visits each dependency's GetLinkInterface;
# ComputeLinkInterface then computes (and diagnoses) the link
# implementation of a static or shared dependency inside the consumer's
# link closure, before that dependency's own linker language is computed.
# The per-configuration order of the warnings shows it under Ninja
# Multi-Config.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_subdirectory(sub)
target_link_libraries(consumer PRIVATE dep)
