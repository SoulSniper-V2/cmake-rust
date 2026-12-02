cmake_minimum_required(VERSION 3.20)
project(deprecation_exclude_from_all_dag C CXX)
# cmGlobalGenerator::IsExcluded evaluates EXCLUDE_FROM_ALL in the root
# directory's configurations with an EXCLUDE_FROM_ALL DAG checker, whose
# custom-transitive-property lookup computes the excluded target's link
# implementation closure: here for Release, the configuration of the
# directory whose progress marks count the excluded dependency.
add_subdirectory(sub1)
add_subdirectory(sub2)
add_library(t0 STATIC t0.c)
set_property(TARGET t0 PROPERTY DEPRECATION "t0 is old")
