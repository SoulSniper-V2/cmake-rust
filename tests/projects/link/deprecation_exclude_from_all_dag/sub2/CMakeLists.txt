add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/t6_gen.c
  BYPRODUCTS t6_side.txt VERBATIM)
add_executable(t6 t6.cpp ${CMAKE_CURRENT_BINARY_DIR}/t6_gen.c)
target_link_libraries(t6 PUBLIC t1)
set(CMAKE_BUILD_TYPE "Release")
