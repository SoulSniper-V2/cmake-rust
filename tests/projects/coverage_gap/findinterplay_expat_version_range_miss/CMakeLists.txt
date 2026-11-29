cmake_minimum_required(VERSION 3.20)
project(findinterplay_expat_version_range_miss C)
find_package(expat 2.8...2.9 CONFIG QUIET)
message(STATUS "found=${expat_FOUND}")
