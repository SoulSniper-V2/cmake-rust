cmake_minimum_required(VERSION 3.20)
project(deprecation_object_library C)
# cmGeneratorTarget::GetSourceFilePaths skips AddObjectEntries for OBJECT
# libraries, so their sources do not compute the link-time implementation;
# cmComputeTargetDepends is the first to resolve (and diagnose) it.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_library(obj OBJECT f.c)
target_link_libraries(obj PRIVATE dep)
add_library(objpub OBJECT f.c)
target_link_libraries(objpub PUBLIC dep)
add_executable(consumer main.c)
target_link_libraries(consumer PRIVATE objpub)
