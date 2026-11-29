cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
target_compile_definitions(app PRIVATE "$<$<CONFIG:Debug,Release>:CFG_MULTI>" "$<$<CONFIG:release>:CFG_LOWER>" "$<$<PLATFORM_ID:Linux>:PLAT_LINUX>" "$<$<PLATFORM_ID:Darwin,Windows>:PLAT_OTHER>")
