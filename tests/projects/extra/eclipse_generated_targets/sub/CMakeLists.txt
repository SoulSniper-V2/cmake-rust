add_library(s STATIC s.cpp)
target_sources(s PUBLIC FILE_SET HEADERS BASE_DIRS ../inc FILES ../inc/a.h)
add_custom_target(sub_late COMMAND tool)
