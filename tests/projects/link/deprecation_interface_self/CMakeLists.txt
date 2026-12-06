cmake_minimum_required(VERSION 4.1)
project(InterfaceSelf C)
add_library(dep INTERFACE)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")
# LookupLinkItem drops the owner's name from INTERFACE_LINK_LIBRARIES
# before calling ResolveLinkItem.
target_link_libraries(dep INTERFACE dep)
add_executable(app main.c)
target_link_libraries(app PRIVATE dep)
