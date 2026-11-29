#include "cutil.h"

#ifndef DIR_DEF
#error DIR_DEF missing
#endif
#ifndef ZED_PUBLIC
#error ZED_PUBLIC missing
#endif
#ifndef ALPHA_PUBLIC
#error ALPHA_PUBLIC missing
#endif

int cutil_value(void)
{
  return DIR_DEF + ZED_PUBLIC + ALPHA_PUBLIC;
}
