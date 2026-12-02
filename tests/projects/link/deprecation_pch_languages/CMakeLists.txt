cmake_minimum_required(VERSION 3.20)
project(deprecation_pch_languages C CXX)
# cmLocalGenerator::AddPchDependencies adds each language's PCH source and
# header (cmGeneratorTarget::AddSource, which clears the sources cache and
# the link implementation maps) before the next language's GetPchSource.
# The CXX precompile headers therefore recompute, and diagnose, the link
# implementation that the C pass found cached.
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_executable(app main.cpp side.c)
target_link_libraries(app PRIVATE dep)
target_precompile_headers(app PRIVATE pch.h)
