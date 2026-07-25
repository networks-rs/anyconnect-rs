#ifdef _WIN32
#include <winsock2.h>
#endif

/*
 * OpenConnect compiles its library with this layout. The define exposes the
 * second-auth choice metadata and flag which are intentionally hidden from
 * older source-compatible consumers, while retaining the same public ABI.
 */
#define __OPENCONNECT_PRIVATE__
#include <openconnect.h>
