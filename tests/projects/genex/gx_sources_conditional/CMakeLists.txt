cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app "$<1:main.c>" "$<0:missing.c>" "$<IF:1,main2.c,missing2.c>")
