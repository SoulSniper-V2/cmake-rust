project(Inner VERSION 3.4.5 DESCRIPTION "inner" HOMEPAGE_URL "https://example.invalid/inner" LANGUAGES NONE)
message("inner pv=${PROJECT_VERSION} cmake=${CMAKE_PROJECT_VERSION} desc=${PROJECT_DESCRIPTION}/${CMAKE_PROJECT_DESCRIPTION}")
message("inner top=${PROJECT_IS_TOP_LEVEL}/${Inner_IS_TOP_LEVEL}/${Outer_IS_TOP_LEVEL}")
