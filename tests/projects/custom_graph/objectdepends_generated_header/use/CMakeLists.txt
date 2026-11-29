add_executable(app main.c)
target_include_directories(app PRIVATE ${CMAKE_BINARY_DIR}/gen/inc)
set_property(SOURCE main.c PROPERTY OBJECT_DEPENDS ${CMAKE_BINARY_DIR}/gen/subdir/../inc/generated.h)
