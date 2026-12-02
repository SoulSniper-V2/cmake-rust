cmake_minimum_required(VERSION 3.20)
project(deprecation_linker_language_closure C CXX)
# cmGeneratorTarget::ComputeLinkClosure computes the link implementation
# (with TransitiveLinkImpl following each item's interface) and visits the
# linked targets even when LINKER_LANGUAGE or HAS_CXX fixes the language;
# the property only skips the selection and the second pass.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_library(iface_user STATIC f.c)
target_link_libraries(iface_user INTERFACE dep)
add_library(fixed SHARED f.c)
set_target_properties(fixed PROPERTIES LINKER_LANGUAGE CXX)
target_link_libraries(fixed PUBLIC iface_user)
target_link_libraries(fixed PRIVATE dep)
add_library(has_cxx SHARED f.c)
set_property(TARGET has_cxx PROPERTY HAS_CXX ON)
target_link_libraries(has_cxx PUBLIC iface_user)
target_link_libraries(has_cxx PRIVATE dep)
add_library(plain SHARED f.c)
target_link_libraries(plain PRIVATE fixed has_cxx dep)
