cmake_minimum_required(VERSION 3.20)
project(deprecation_interface_all_done C)
# GetLinkInterface runs ComputeLinkInterface (which reads a static
# library's link implementation) once per interface entry (AllDone).
# Tracing "lib"'s $<TARGET_FILE:lib> completes "dep"'s "" interface; the
# traced sources of "dep" then clear its link implementation but not that
# interface entry, which every later head reuses.  So "obj"'s link closure
# does not read "dep"'s implementation again: that happens (and diagnoses)
# only when "lib"'s link information asks for "dep"'s linker language.
add_subdirectory(lib)
add_subdirectory(dep)
add_library(obj OBJECT obj.c)
target_link_libraries(obj PRIVATE lib)
