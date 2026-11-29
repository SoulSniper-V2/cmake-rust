set_source_files_properties(${CMAKE_BINARY_DIR}/gen/generated.c PROPERTIES GENERATED TRUE)
add_executable(app main.c ${CMAKE_BINARY_DIR}/gen/generated.c)
