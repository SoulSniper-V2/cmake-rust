cmake_minimum_required(VERSION 3.20)
project(UsageTransitiveLinkProps C)

add_library(a STATIC a.c)
set_property(TARGET a PROPERTY CUSTOM_L -Wl,--as-needed)
set_property(TARGET a PROPERTY TRANSITIVE_LINK_PROPERTIES CUSTOM_L)
target_link_options(a INTERFACE $<TARGET_PROPERTY:a,CUSTOM_L>)
add_executable(app main.c)
target_link_libraries(app PRIVATE a)
