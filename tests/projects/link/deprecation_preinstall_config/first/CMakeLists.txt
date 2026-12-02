project(first C)
add_executable(first first.cpp)
target_link_libraries(first PUBLIC old)
set(CMAKE_BUILD_TYPE "Release")
