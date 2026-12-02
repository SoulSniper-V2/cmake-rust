cmake_minimum_required(VERSION 3.20)
project(deprecation_directory_configs C)
# Single-config generators read each directory's own CMAKE_BUILD_TYPE
# (cmMakefile::GetGeneratorConfigs).  The QtAutoGen initializer
# (GetAllConfigCompileLanguages) and DiscoverSyntheticTargets use the
# configuration of the target's directory, so ComputeTargetCompileFeatures
# finds that configuration's link implementation already computed and does
# not diagnose it again.
set(CMAKE_BUILD_TYPE "MinSizeRel")
add_subdirectory(library)
add_library(old INTERFACE)
add_library(wrapper INTERFACE)
target_link_libraries(wrapper INTERFACE old)
set_property(TARGET old PROPERTY DEPRECATION "old is old")
