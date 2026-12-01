set(CMAKE_BUILD_TYPE Debug)
add_library(t STATIC ../a.c)
set_property(TARGET t PROPERTY LINK_LIBRARIES_ONLY_TARGETS ON)
target_link_libraries(t INTERFACE $<$<CONFIG:Debug>:notatarget>)
