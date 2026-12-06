cmake_minimum_required(VERSION 4.1)
project(selfsrc C)
add_executable(app)
set_target_properties(app PROPERTIES SOURCES "$<TARGET_PROPERTY:app,SOURCES>")
