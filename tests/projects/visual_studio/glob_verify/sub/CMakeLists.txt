file(GLOB headers CONFIGURE_DEPENDS "*.h")
add_library(headers INTERFACE ${headers})
add_custom_target(show ALL COMMAND ${CMAKE_COMMAND} -E echo shown SOURCES ${headers})
