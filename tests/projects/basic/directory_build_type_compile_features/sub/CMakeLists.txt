set(CMAKE_BUILD_TYPE Debug)
add_library(t STATIC ../a.c)
target_compile_features(t PRIVATE $<$<CONFIG:Debug>:c_std_bogus>)
