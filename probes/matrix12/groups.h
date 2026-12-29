// One file for each group of the list, in the order in which they run. A file that is not there yet is no mistake: its cells
// have no code, and tools/check-matrix12 leaves them out.
//
// A file has procedures, a table `static const Work NAME_works[]`, and at its end GROUP(NAME) and the new LAST_GROUP.
#if __has_include("caps.h")
#include "caps.h"
#endif
#if __has_include("make.h")
#include "make.h"
#endif
#if __has_include("copy.h")
#include "copy.h"
#endif
#if __has_include("read.h")
#include "read.h"
#endif
#if __has_include("store.h")
#include "store.h"
#endif
#if __has_include("draw.h")
#include "draw.h"
#endif
#if __has_include("depth.h")
#include "depth.h"
#endif
#if __has_include("state.h")
#include "state.h"
#endif
#if __has_include("clear.h")
#include "clear.h"
#endif
#if __has_include("mips.h")
#include "mips.h"
#endif
#if __has_include("alias.h")
#include "alias.h"
#endif
#if __has_include("buffer.h")
#include "buffer.h"
#endif
#if __has_include("msaa.h")
#include "msaa.h"
#endif
#if __has_include("sampler.h")
#include "sampler.h"
#endif
#if __has_include("behave.h")
#include "behave.h"
#endif
