cmake_minimum_required(VERSION 4.1)
project(missingcfg C)
add_library(x SHARED x.c)
install(TARGETS x LIBRARY DESTINATION lib)
