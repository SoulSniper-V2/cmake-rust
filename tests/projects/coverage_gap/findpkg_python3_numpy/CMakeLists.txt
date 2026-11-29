cmake_minimum_required(VERSION 3.20)
project(findpkg_python3_numpy C)
find_package(Python3 COMPONENTS Interpreter Development NumPy REQUIRED)
message(STATUS "found")
