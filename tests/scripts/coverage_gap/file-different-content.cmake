file(WRITE a.txt "one\n")
file(WRITE b.txt "two\n")
file(DIFFERENT result FILES a.txt b.txt)
message("result=${result}")
