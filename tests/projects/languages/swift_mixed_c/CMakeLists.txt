cmake_minimum_required(VERSION 3.28)
cmake_policy(SET CMP0157 NEW)
project(SwiftMixed LANGUAGES C Swift)
add_executable(app main.c util.swift)
