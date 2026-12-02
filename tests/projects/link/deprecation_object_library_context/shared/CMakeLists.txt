set(CMAKE_BUILD_TYPE "Debug")
add_library(shared SHARED shared.c)
target_link_libraries(shared PUBLIC objs)
