#include <gpac/tools.h>
#include <gpac/version.h>
#include <gpac/list.h>
#include <gpac/bitstream.h>
#include <gpac/filters.h>

int gpac_smoke(void) {
    unsigned char bytes[] = {0x12, 0x34, 0x56, 0x78};
    int value = 73;
    GF_List *list = gf_list_new();
    if (!list) return 1;
    if (gf_list_add(list, &value) != GF_OK) return 2;
    if (gf_list_get(list, 0) != &value || gf_list_count(list) != 1) return 3;
    gf_list_del(list);
    GF_BitStream *stream = gf_bs_new(bytes, sizeof(bytes), GF_BITSTREAM_READ);
    if (!stream) return 4;
    u32 word = gf_bs_read_u32(stream);
    gf_bs_del(stream);
    if (word != 0x12345678) return 5;
    if (gf_sys_init(GF_MemTrackerNone, "0") != GF_OK) return 6;
    GF_FilterSession *session = gf_fs_new_defaults(0);
    if (!session) { gf_sys_close(); return 7; }
    gf_fs_del(session);
    gf_sys_close();
    return 0;
}
