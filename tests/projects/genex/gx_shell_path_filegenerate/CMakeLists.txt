cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(GENERATE OUTPUT shell-$<CONFIG>.txt CONTENT "$<SHELL_PATH:/tmp/a$<SEMICOLON>/opt/b>
")
