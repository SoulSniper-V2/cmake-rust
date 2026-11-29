cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
target_link_options(app PRIVATE "$<$<COMPILE_FEATURES:c_std_11>:-Wl,--as-needed>")
