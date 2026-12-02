add_library(obj OBJECT obj.c)
target_link_libraries(obj PRIVATE dep)
set(CMAKE_BUILD_TYPE "Debug")
