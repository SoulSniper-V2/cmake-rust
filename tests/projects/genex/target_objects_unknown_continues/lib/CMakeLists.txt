add_library(lib SHARED lib.cpp)
target_sources(lib PRIVATE $<TARGET_OBJECTS:missing>)
