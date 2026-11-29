#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif

int foo(void); EXPORT int bar(void){return foo();}
