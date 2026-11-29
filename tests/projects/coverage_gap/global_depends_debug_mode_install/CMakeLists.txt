cmake_minimum_required(VERSION 3.20)
project(DebugInstall NONE)
set_property(GLOBAL PROPERTY GLOBAL_DEPENDS_DEBUG_MODE ON)
install(FILES artifact.txt DESTINATION share/debug)
