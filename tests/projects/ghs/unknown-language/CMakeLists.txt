# cmGlobalGhsMultiGenerator does not call ResolveLanguageCompiler (only the
# Ninja and Makefile generators do), so a language without a compiler is
# reported once, without "CMAKE_<LANG>_COMPILER not set, after EnableLanguage".
cmake_minimum_required(VERSION 4.1)
project(GhsUnknownLanguage C CCXX)
