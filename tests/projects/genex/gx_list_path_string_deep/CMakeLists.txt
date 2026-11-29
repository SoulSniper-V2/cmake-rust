cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(GENERATE OUTPUT deep-$<CONFIG>.txt CONTENT "list=$<LIST:LENGTH,a$<SEMICOLON>b$<SEMICOLON>c>|$<LIST:FIND,a$<SEMICOLON>b$<SEMICOLON>c,c>|$<LIST:JOIN,a$<SEMICOLON>b,+>
path=$<PATH:HAS_EXTENSION,/tmp/a.txt>|$<PATH:GET_STEM,/tmp/a.txt>|$<PATH:REPLACE_FILENAME,/tmp/a.txt,b.md>|$<PATH:NORMAL_PATH,/tmp/x/../y>
logic=$<IF:$<AND:$<STREQUAL:a,a>,$<NOT:$<BOOL:OFF>>>,yes,no>|q$<QUOTE>c$<COMMA>s$<SEMICOLON>x$<ANGLE-R>
")
