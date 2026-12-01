cmake_minimum_required(VERSION 3.28)
project(CF C)
# ComputeTargetCompileFeatures evaluates each directory's own
# configurations: the unknown feature only the Debug subdirectory
# requests is diagnosed.
add_subdirectory(sub)
