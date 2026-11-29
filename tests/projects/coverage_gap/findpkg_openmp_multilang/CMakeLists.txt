cmake_minimum_required(VERSION 3.20)
project(findpkg_openmp_multilang C CXX)
find_package(OpenMP COMPONENTS C CXX REQUIRED)
message(STATUS "found")
