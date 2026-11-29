cmake_minimum_required(VERSION 3.20)
project(RuleLaunchCustom LANGUAGES NONE)
set_property(GLOBAL PROPERTY RULE_LAUNCH_CUSTOM "/usr/bin/env")
add_custom_target(go ALL COMMAND "${CMAKE_COMMAND}" -E echo hello)
