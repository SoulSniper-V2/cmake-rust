cmake_minimum_required(VERSION 3.20)
project(deprecation_imported_interface C)
# AddAutomaticSources ends with ClearLinkInterfaceCache on every local
# generator's GeneratorTargets.  Imported targets are not among them, so the
# link interface of an imported target is resolved (and diagnosed) only in
# the first epoch.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_library(imp INTERFACE IMPORTED)
set_property(TARGET imp PROPERTY INTERFACE_LINK_LIBRARIES dep)
add_library(middle STATIC f.c)
target_link_libraries(middle PUBLIC imp)
add_executable(consumer main.c)
target_link_libraries(consumer PRIVATE middle)
