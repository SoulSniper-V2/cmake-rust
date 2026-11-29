cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
file(GENERATE OUTPUT pol-$<CONFIG>.txt TARGET app CONTENT "cmp0131=$<TARGET_POLICY:CMP0131> cmp0119=$<TARGET_POLICY:CMP0119>
")
