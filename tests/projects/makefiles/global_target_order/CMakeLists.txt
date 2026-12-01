cmake_minimum_required(VERSION 3.20)
project(GlobalTargetOrder C)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
# cmGlobalGenerator::ComputeTargetOrder numbers targets dependencies-first
# while walking every directory in order, so a target in "a" that links
# "second" makes "b" generate "second" before "first".
add_subdirectory(a)
add_subdirectory(b)
