cmake_minimum_required(VERSION 4.1)
project(x C)
file(GENERATE OUTPUT obj-$<CONFIG>.txt CONTENT "$<TARGET_OBJECTS:no_such_target>
")
