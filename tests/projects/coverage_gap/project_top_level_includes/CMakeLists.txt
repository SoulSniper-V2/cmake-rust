cmake_minimum_required(VERSION 3.20)
set(CMAKE_PROJECT_TOP_LEVEL_INCLUDES top1.cmake top2.cmake)
project(TopInc LANGUAGES NONE)
message("order=${order}")
