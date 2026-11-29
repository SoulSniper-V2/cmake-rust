cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(GENERATE OUTPUT bad-$<CONFIG>.txt CONTENT "$<CONFIG
")
