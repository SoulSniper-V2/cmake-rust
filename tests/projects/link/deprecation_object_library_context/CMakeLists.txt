cmake_minimum_required(VERSION 3.20)
project(deprecation_object_library_context C)
# The objects of a linked OBJECT library ($<TARGET_OBJECTS:objs> added by
# AddObjectEntries) make the consumer's sources depend on the configuration
# only if the object library's own sources do (TargetObjectsNode with
# EvaluateForBuildsystem on a generator without cross-config support).
# So the File API's configuration "" reuses the Debug sources of "shared"
# (GetKindedSources), and only its link closure, link information and
# compile flags compute, and diagnose, again, in that order.
add_subdirectory(shared)
add_library(objs OBJECT objs.c)
set_property(TARGET objs PROPERTY DEPRECATION "objs is old")
