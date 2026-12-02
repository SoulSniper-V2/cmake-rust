cmake_minimum_required(VERSION 3.28)
project(Bdb CXX)
# The cmake_build_database targets are created on the top directory at
# generate time (cmMakefile::AddNewUtilityTarget): the final CMAKE_FOLDER
# initializes their FOLDER and the directory frame is their backtrace.
set(CMAKE_EXPERIMENTAL_EXPORT_BUILD_DATABASE "73194a1d-c0b5-41b9-9190-a4512925e192")
set(CMAKE_EXPORT_BUILD_DATABASE ON)
add_library(user STATIC user.cxx)
set(CMAKE_FOLDER late_folder)
