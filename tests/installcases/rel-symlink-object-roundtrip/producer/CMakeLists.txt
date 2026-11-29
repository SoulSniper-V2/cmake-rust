cmake_minimum_required(VERSION 4.1)
project(objrel C)
add_library(obj OBJECT obj.c)
install(TARGETS obj OBJECTS DESTINATION obj/objects-$<CONFIG>)
