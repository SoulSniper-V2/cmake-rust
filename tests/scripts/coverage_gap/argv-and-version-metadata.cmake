get_filename_component(argv0_name "${CMAKE_ARGV0}" NAME)
message("argv0-name=${argv0_name} argc=${CMAKE_ARGC} v1=[${CMAKE_ARGV1}] v2=[${CMAKE_ARGV2}]")
message("version=${CMAKE_MAJOR_VERSION}.${CMAKE_MINOR_VERSION}.${CMAKE_PATCH_VERSION}.${CMAKE_TWEAK_VERSION}")
message("cachever=${CMAKE_CACHE_MAJOR_VERSION}.${CMAKE_CACHE_MINOR_VERSION}.${CMAKE_CACHE_PATCH_VERSION}")
