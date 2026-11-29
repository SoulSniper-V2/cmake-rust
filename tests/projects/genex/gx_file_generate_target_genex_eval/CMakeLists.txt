cmake_minimum_required(VERSION 4.1)
project(x C)
add_library(foo STATIC empty.c)
set_property(TARGET foo PROPERTY CUSTOM_KEYS "$<$<CONFIG:Debug>:FOO_EXTRA_THINGS>")
file(GENERATE OUTPUT eval-$<CONFIG>.txt CONTENT "$<TARGET_GENEX_EVAL:foo,$<TARGET_PROPERTY:foo,CUSTOM_KEYS>>|$<GENEX_EVAL:$<TARGET_PROPERTY:foo,CUSTOM_KEYS>>
")
