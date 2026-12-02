cmake_minimum_required(VERSION 4.1)
project(EclipseEnv C)
# With an MSVC compiler, cmExtraEclipseCDT4Generator::AddEnvVar puts the
# PATH (and INCLUDE, LIB, LIBPATH when set) into the .project environment
# and stores it as a CMAKE_ECLIPSE_ENVVAR_<name> cache entry, saving the
# cache during generation.
add_executable(app main.c)
