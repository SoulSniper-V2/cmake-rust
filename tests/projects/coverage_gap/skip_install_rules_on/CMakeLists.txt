cmake_minimum_required(VERSION 3.20)
project(SkipInstall LANGUAGES NONE)
set(CMAKE_SKIP_INSTALL_RULES ON)
install(FILES missing.txt DESTINATION share)
