cmake_minimum_required(VERSION 3.28)
project(RaisedStandard CXX)
# A dependency's INTERFACE compile feature raises the consumer's standard
# (LanguageStandardMap), which $<COMPILE_FEATURES> in the File API's
# compile groups must see as well as the build files.
add_library(dep INTERFACE)
target_compile_features(dep INTERFACE cxx_std_20)
target_compile_definitions(dep INTERFACE $<$<COMPILE_FEATURES:cxx_std_20>:HAS20>)
add_library(lib STATIC a.cpp)
set_property(TARGET lib PROPERTY CXX_STANDARD 17)
target_link_libraries(lib PRIVATE dep)
