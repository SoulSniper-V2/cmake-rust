add_library(library SHARED library.c)
target_link_libraries(library PRIVATE wrapper)
set(CMAKE_BUILD_TYPE "")
