cmake_policy(SET CMP0083 OLD)
add_executable(app main.c)
set_property(TARGET app PROPERTY POSITION_INDEPENDENT_CODE TRUE)
