cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(GENERATE OUTPUT misc-$<CONFIG>.txt CONTENT "list=$<LIST:GET,a$<SEMICOLON>b$<SEMICOLON>c,1>|$<LIST:SUBLIST,a$<SEMICOLON>b$<SEMICOLON>c,1,2>
path=$<PATH:GET_FILENAME,/tmp/x/y.txt>|$<PATH:GET_PARENT_PATH,/tmp/x/y.txt>
str=$<LOWER_CASE:AbC>|$<UPPER_CASE:aBc>|$<MAKE_C_IDENTIFIER:9 a-b>
")
