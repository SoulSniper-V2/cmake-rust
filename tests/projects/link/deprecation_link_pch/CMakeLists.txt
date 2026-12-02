cmake_minimum_required(VERSION 3.20)
project(deprecation_link_pch C CXX)
# With CMAKE_LINK_PCH, AddPchDependencies' GetPchFile names the PCH object
# from the target's objects after AddSource(pchSource) cleared its sources:
# the link implementation is recomputed (and diagnosed) there, and the
# reusing target reads the owner's PCH objects.
set(CMAKE_LINK_PCH ON)
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_executable(app main.cpp side.c)
target_link_libraries(app PRIVATE dep)
target_precompile_headers(app PRIVATE pch.h)
add_library(reuser STATIC side.c main.cpp)
target_link_libraries(reuser PRIVATE dep)
set_property(TARGET reuser PROPERTY PRECOMPILE_HEADERS_REUSE_FROM app)
