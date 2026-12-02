cmake_minimum_required(VERSION 3.20)
project(target_objects_unknown_continues C CXX)
# Generator expression errors in the QtAutoGen initializer's source probe
# are not initialization failures: generation continues, reporting the
# error again where each later phase evaluates the sources, and finishes
# with "Generate step failed".
add_subdirectory(lib)
