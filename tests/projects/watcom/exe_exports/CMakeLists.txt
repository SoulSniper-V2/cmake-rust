cmake_minimum_required(VERSION 4.1)
project(watcom_exe_exports C)
# Executable import-library creation via CMAKE_<lang>_CREATE_IMPORT_LIBRARY.
add_executable(app main.c)
set_target_properties(app PROPERTIES ENABLE_EXPORTS ON)
