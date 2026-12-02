# SystemTools::MakeDirectory creates each parent ignoring errors and reports
# only the last component's error: under a dangling symlink "dir" that is
# ENOENT, not the EEXIST of creating "dir" itself.
file(CREATE_LINK nowhere dir SYMBOLIC)
file(MAKE_DIRECTORY dir/sub RESULT result)
message("[${result}]")
file(WRITE plain "")
file(MAKE_DIRECTORY plain/sub RESULT result)
message("[${result}]")
file(MAKE_DIRECTORY dir/sub)
