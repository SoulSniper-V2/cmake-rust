cmake_minimum_required(VERSION 3.20)
project(deprecation_frequency C)
# cmGeneratorTarget::ResolveLinkItem warns once per resolution of a
# deprecated target, so the warning count follows the memoized link
# implementation/interface computations and their cache epochs: the AUTOGEN
# compile-language probe and compile-feature computation share the caches
# (ClearSourcesCache keeps the link interface maps), and AddAutomaticSources
# clears both before generation.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_library(lib STATIC f.c)
target_link_libraries(lib PUBLIC dep)
add_executable(through_lib main.c)
target_link_libraries(through_lib PRIVATE lib)
add_library(ifc INTERFACE)
target_link_libraries(ifc INTERFACE dep)
add_executable(through_ifc main.c)
target_link_libraries(through_ifc PRIVATE ifc)
