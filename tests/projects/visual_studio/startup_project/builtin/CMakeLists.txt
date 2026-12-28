project(Builtin C)
add_executable(built ../main.c)
set_property(DIRECTORY PROPERTY VS_STARTUP_PROJECT ZERO_CHECK)
