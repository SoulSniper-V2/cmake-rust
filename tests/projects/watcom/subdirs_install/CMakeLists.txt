cmake_minimum_required(VERSION 4.1)
project(watcom_subdirs_install C CXX)
add_subdirectory(lib)
add_subdirectory(app)
install(TARGETS wcore wapp
  RUNTIME DESTINATION bin
  ARCHIVE DESTINATION lib
  LIBRARY DESTINATION lib)
