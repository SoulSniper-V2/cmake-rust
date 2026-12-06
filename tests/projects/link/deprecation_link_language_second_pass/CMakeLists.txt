cmake_minimum_required(VERSION 4.1)
project(LinkLanguageSecondPass C)
add_library(old STATIC old.c)
set_property(TARGET old PROPERTY DEPRECATION "Use another library")
add_library(wrapper STATIC wrapper.c)
target_link_libraries(wrapper PRIVATE old)
add_executable(app main.c)
# ComputeLinkClosure's second pass completes wrapper's full interface.
# ComputeLinkInterface resets the static implementation when reading both
# the private shared dependencies and the propagated implementation languages.
target_link_libraries(app PRIVATE wrapper "$<$<LINK_LANGUAGE:C>:old>")
