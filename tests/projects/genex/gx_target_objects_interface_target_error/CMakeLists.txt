cmake_minimum_required(VERSION 4.1)
project(x C)
add_library(iface INTERFACE)
file(GENERATE OUTPUT obj-$<CONFIG>.txt CONTENT "$<TARGET_OBJECTS:iface>
")
