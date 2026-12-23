#include <nuttx/fs/fs.h>
#include <nuttx/fs/partition.h>
#include <nuttx/input/touchscreen.h>
#include <nuttx/usb/cdcacm.h>
#include <nuttx/video/fb.h>

#ifndef FBIO_UPDATE
#define FBIO_UPDATE _FBIOC(0x0007)
#endif
