project(Missing C)
add_executable(lost ../main.c)
set_property(DIRECTORY PROPERTY VS_STARTUP_PROJECT nowhere)
