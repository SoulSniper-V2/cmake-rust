cmake_minimum_required(VERSION 3.20)
project(RuleLaunchCustomPlaceholders LANGUAGES NONE)
set_property(GLOBAL PROPERTY RULE_LAUNCH_CUSTOM "/usr/bin/env RULE_TARGET=<TARGET_NAME> RULE_TYPE=<TARGET_TYPE> RULE_ROLE=<ROLE> RULE_OUT=<OUTPUT>")
install(FILES artifact.txt DESTINATION share/launcher)
