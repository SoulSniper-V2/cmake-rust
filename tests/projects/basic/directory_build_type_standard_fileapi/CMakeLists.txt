cmake_minimum_required(VERSION 3.28)
project(StandardFileApi CXX)
# ComputeTargetCompileFeatures fills LanguageStandardMap only for each
# target's own directory configurations.  The File API reports the top
# directory's (empty) configuration, which reads the CXX_STANDARD property
# rather than the feature-raised standard.
add_subdirectory(sub)
