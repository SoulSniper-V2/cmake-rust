add_library(objects OBJECT objects.cpp)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/app_gen.c
  COMMAND ${CMAKE_COMMAND} -E echo "int app_gen(void) { return 2; }" > app_gen.c
  VERBATIM)
add_executable(app app.c ${CMAKE_CURRENT_BINARY_DIR}/app_gen.c)
target_link_libraries(app PRIVATE dep)
