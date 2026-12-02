add_executable(up ../main.c ${CMAKE_BINARY_DIR}/gen.c)
add_dependencies(up gen)
