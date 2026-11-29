cmake_minimum_required(VERSION 3.20)
project(AbsErr LANGUAGES NONE)
set(CMAKE_ERROR_ON_ABSOLUTE_INSTALL_DESTINATION ON)
install(FILES missing.txt DESTINATION /opt/coverage-gap)
