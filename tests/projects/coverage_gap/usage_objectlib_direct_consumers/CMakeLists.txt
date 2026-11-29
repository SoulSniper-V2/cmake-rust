cmake_minimum_required(VERSION 3.20)
project(Pusageobjectlibdirectconsumers C)

add_library(obj OBJECT a.c)
set_target_properties(obj PROPERTIES POSITION_INDEPENDENT_CODE ON)
add_library(st STATIC b.c $<TARGET_OBJECTS:obj>)
add_library(sh SHARED c.c $<TARGET_OBJECTS:obj>)
add_executable(app main.c $<TARGET_OBJECTS:obj>)
