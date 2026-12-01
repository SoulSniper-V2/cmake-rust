link_libraries(m)
add_library(s STATIC s.c)
target_sources(s PUBLIC FILE_SET HEADERS BASE_DIRS inc FILES inc/s.h)
set_target_properties(s PROPERTIES VERIFY_INTERFACE_HEADER_SETS ON)
