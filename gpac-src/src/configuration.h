#ifndef _GF_CONFIG_H_
#define _GF_CONFIG_H_
#if defined(_WIN32) && !defined(WIN32)
#define WIN32
#endif
#include <stdint.h>
#define GPAC_CONFIGURATION "gpac-src: static, no optional external dependencies"
#define GPAC_STATIC_BUILD
#define GPAC_STATIC_MODULES
#define GPAC_DISABLE_ZLIB
#define GPAC_DISABLE_RMTWS
#define GPAC_DISABLE_COMPOSITOR
#define GPAC_DISABLE_FONTS
#define GPAC_DISABLE_3D
#define GPAC_DISABLE_RESAMPLE
#define GPAC_DISABLE_DOC
#define GPAC_SCHED_DEFAULT "free"
