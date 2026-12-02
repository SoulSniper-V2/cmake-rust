cmake_minimum_required(VERSION 3.28)
project(CF CXX)
# A $<COMPILE_FEATURES> in the link implementation sees the CXX_STANDARD
# property (LanguageStandardMap is not filled yet).  When the features the
# link implementation brings in then raise the standard,
# cmLocalGenerator::AddCompileOptions rejects the cycle.
add_library(empty1 empty.cpp b.cpp)
set_property(TARGET empty1 PROPERTY CXX_STANDARD 98)
add_library(empty2 INTERFACE)
add_library(empty3 INTERFACE)
target_compile_features(empty3 INTERFACE cxx_std_11)
target_link_libraries(empty1 $<$<COMPILE_FEATURES:cxx_std_11>:empty2> empty3)
add_executable(x empty.cpp)
set_property(TARGET x PROPERTY CXX_STANDARD 11)
target_link_libraries(x $<$<COMPILE_FEATURES:cxx_std_14>:empty2> empty3)
target_compile_features(x PRIVATE cxx_std_14)
# Solved: the genex no longer depends on a standard the features raise.
add_library(ok empty.cpp)
target_link_libraries(ok $<$<COMPILE_FEATURES:cxx_std_11>:empty2> empty3)
