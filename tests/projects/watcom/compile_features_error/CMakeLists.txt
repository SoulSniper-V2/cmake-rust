cmake_minimum_required(VERSION 4.1)
project(watcom_compile_features CXX)
# OpenWatcom defines no CMAKE_CXX_COMPILE_FEATURES; generation must diagnose
# transitive INTERFACE compile features via CheckCompileFeaturesAvailable.
add_library(dep INTERFACE)
target_compile_features(dep INTERFACE cxx_std_20)
add_library(lib STATIC a.cpp)
target_link_libraries(lib PRIVATE dep)
