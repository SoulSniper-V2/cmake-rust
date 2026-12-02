cmake_minimum_required(VERSION 3.28)
project(CF CXX)
# cmStandardLevelResolver::HaveStandardAvailable: $<COMPILE_FEATURES> is 1
# only when the target's standard (computed from its compile features or
# CXX_STANDARD, else the compiler default) provides the feature.
add_library(a STATIC a.cpp)
target_compile_definitions(a PRIVATE $<$<COMPILE_FEATURES:cxx_std_20>:HAS20> $<$<COMPILE_FEATURES:cxx_std_14>:HAS14>)
add_library(b STATIC a.cpp)
target_compile_features(b PRIVATE cxx_std_20)
target_compile_definitions(b PRIVATE $<$<COMPILE_FEATURES:cxx_std_20>:HAS20> $<$<COMPILE_FEATURES:cxx_std_23>:HAS23>)
add_library(c STATIC a.cpp)
set_property(TARGET c PROPERTY CXX_STANDARD 11)
target_compile_definitions(c PRIVATE $<$<COMPILE_FEATURES:cxx_std_14>:HAS14>)
file(GENERATE OUTPUT f.txt CONTENT "$<TARGET_GENEX_EVAL:a,$<COMPILE_FEATURES:cxx_std_20>>\n" TARGET a)
