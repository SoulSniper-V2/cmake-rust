add_library(consumer STATIC consumer.cpp)
target_link_libraries(consumer PRIVATE old)
set(CMAKE_BUILD_TYPE "Release")
