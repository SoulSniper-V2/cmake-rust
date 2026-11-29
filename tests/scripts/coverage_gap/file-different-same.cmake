file(WRITE a.txt "same\n")
file(WRITE b.txt "same\n")
file(DIFFERENT result FILES a.txt b.txt)
message("result=${result}")
