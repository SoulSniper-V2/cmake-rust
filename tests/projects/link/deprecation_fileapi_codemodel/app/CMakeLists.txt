add_executable(app main.cpp helper.c)
target_sources(app PRIVATE $<TARGET_OBJECTS:objs>)
