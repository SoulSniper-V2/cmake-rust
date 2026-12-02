set(CMAKE_BUILD_TYPE "Debug")
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/t4_gen.c
  BYPRODUCTS t4_side.txt VERBATIM)
add_library(t4 STATIC t4.cpp ${CMAKE_CURRENT_BINARY_DIR}/t4_gen.c)
target_sources(t4 PRIVATE $<TARGET_OBJECTS:t1>)
