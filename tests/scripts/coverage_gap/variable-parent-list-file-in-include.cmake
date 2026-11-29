file(WRITE inc.cmake "message(\"child parent=${CMAKE_PARENT_LIST_FILE} name=${CMAKE_LIST_FILE_NAME}\")\n")
include(inc.cmake)
message("top parent=[${CMAKE_PARENT_LIST_FILE}] name=${CMAKE_LIST_FILE_NAME}")
