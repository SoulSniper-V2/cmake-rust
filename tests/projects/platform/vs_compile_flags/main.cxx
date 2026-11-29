#include "cutil.h"
#include "local.h"
#include <sys.h>

#ifndef DIR_DEF
#error DIR_DEF missing
#endif
#ifndef ZED_DEF
#error ZED_DEF missing
#endif
#ifndef ALPHA_DEF
#error ALPHA_DEF missing
#endif
#ifndef QUOTED_DEF
#error QUOTED_DEF missing
#endif
#ifndef ZED_PUBLIC
#error ZED_PUBLIC missing
#endif
#ifdef _DEBUG
#ifndef DEBUG_ONLY
#error DEBUG_ONLY missing
#endif
#endif

int main()
{
  return cutil_value() == LOCAL_VALUE + SYS_VALUE ? 0 : 1;
}
