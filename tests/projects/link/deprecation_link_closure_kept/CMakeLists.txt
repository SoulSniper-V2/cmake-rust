cmake_minimum_required(VERSION 3.20)
project(deprecation_link_closure_kept C CXX)
# ClearSourcesCache never clears LinkClosureMap: the linker language that
# $<TARGET_FILE:t1> computed while tracing the POST_BUILD command is still
# known when ComputeTargetManifest asks for it, so only t2's closure is
# computed there, and t1's link implementation is computed (and diagnosed)
# again by ComputeTargetDepends.
add_library(t0 STATIC t0.cpp)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/t1_gen.c
  BYPRODUCTS t1_side.txt VERBATIM)
add_executable(t1 t1.cpp ${CMAKE_CURRENT_BINARY_DIR}/t1_gen.c)
add_library(t2 SHARED t2.cpp)
target_link_libraries(t1 PRIVATE $<LINK_ONLY:t0>)
target_link_libraries(t2 PRIVATE t0)
add_custom_command(TARGET t1 POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo "$<TARGET_FILE:t1>" VERBATIM)
set_property(TARGET t0 PROPERTY DEPRECATION "t0 is old")
