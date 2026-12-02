add_library(c STATIC ../a.cpp)
set_property(TARGET c PROPERTY FOLDER cfold)
add_library(d STATIC ../a.cpp)
set(CMAKE_FOLDER sub_late)
