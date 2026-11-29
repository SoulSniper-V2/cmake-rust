cmake_minimum_required(VERSION 3.20)
project(Pusagebuildinstalllinkinterfaces C)

add_library(a STATIC a.c)
add_library(iface INTERFACE)
target_link_libraries(iface INTERFACE $<BUILD_INTERFACE:a> $<INSTALL_INTERFACE:not-in-build>)
add_executable(app main.c)
target_link_libraries(app PRIVATE iface)
