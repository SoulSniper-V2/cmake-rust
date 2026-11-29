cmake_minimum_required(VERSION 3.20)
project(findinterplay_expat_version_range_hit C)
find_package(expat 2.5...2.7 CONFIG REQUIRED)
message(STATUS "version=${expat_VERSION}")
