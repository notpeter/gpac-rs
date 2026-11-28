/* A seekable, bounded single-file output. All callbacks stay on the C side. */
#include <gpac/filters.h>
#include <stdint.h>
#include <string.h>

void *gpac_rs_load(void *session, int32_t kind, const char *spec, int32_t *error);

typedef struct GPAC_RS_Output GPAC_RS_Output;
typedef struct GPAC_RS_OutputFile {
    GF_FileIO *io;
    GPAC_RS_Output *output;
    struct GPAC_RS_OutputFile *next;
    size_t position;
    Bool append;
} GPAC_RS_OutputFile;

struct GPAC_RS_Output {
    uint8_t *data;
    size_t size, capacity, limit;
    GF_Err error;
    GPAC_RS_OutputFile *files;
};

static GF_Err output_fail(GPAC_RS_Output *output, GF_Err error)
{
    if (!output->error) output->error = error;
    return output->error;
}

static GF_Err output_seek(GF_FileIO *io, u64 offset, s32 whence)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    GPAC_RS_Output *output = file->output;
    size_t base;
    if (output->error) return output->error;
    if (whence == SEEK_SET) base = 0;
    else if (whence == SEEK_CUR) base = file->position;
    else if (whence == SEEK_END) base = output->size;
    else return output_fail(output, GF_BAD_PARAM);

    /* GPAC passes signed relative offsets through an unsigned callback type.
       Decode the magnitude without implementation-defined unsigned-to-signed
       casts or overflowing at INT64_MIN. SEEK_SET remains nonnegative. */
    if (offset > INT64_MAX) {
        u64 magnitude = UINT64_MAX - offset + 1;
        if (whence == SEEK_SET || magnitude > base)
            return output_fail(output, GF_BAD_PARAM);
        file->position = base - (size_t) magnitude;
    } else {
        if (offset > output->limit - base)
            return output_fail(output, GF_BUFFER_TOO_SMALL);
        file->position = base + (size_t) offset;
    }
    return GF_OK;
}

static u32 output_read(GF_FileIO *io, u8 *buffer, u32 bytes)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    GPAC_RS_Output *output = file->output;
    if (output->error || file->position >= output->size) return 0;
    if (bytes > output->size - file->position)
        bytes = (u32) (output->size - file->position);
    if (bytes) memcpy(buffer, output->data + file->position, bytes);
    file->position += bytes;
    return bytes;
}

static u32 output_write(GF_FileIO *io, u8 *buffer, u32 bytes)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    GPAC_RS_Output *output = file->output;
    size_t end;
    if (output->error || !bytes) return 0; /* zero-byte write is fflush */
    if (file->append) file->position = output->size;
    if (bytes > output->limit - file->position) {
        output_fail(output, GF_BUFFER_TOO_SMALL);
        return 0;
    }
    end = file->position + bytes;
    if (end > output->capacity) {
        size_t capacity = output->capacity;
        uint8_t *data;
        if (!capacity) capacity = output->limit < 4096 ? output->limit : 4096;
        while (capacity < end) {
            if (capacity > output->limit / 2) {
                capacity = output->limit;
                break;
            }
            capacity *= 2;
        }
        data = gf_realloc(output->data, capacity);
        if (!data) {
            output_fail(output, GF_OUT_OF_MEM);
            return 0;
        }
        output->data = data;
        output->capacity = capacity;
    }
    if (file->position > output->size)
        memset(output->data + output->size, 0, file->position - output->size);
    memcpy(output->data + file->position, buffer, bytes);
    file->position = end;
    if (end > output->size) output->size = end;
    return bytes;
}

static s64 output_tell(GF_FileIO *io)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    return (s64) file->position;
}

static Bool output_eof(GF_FileIO *io)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    return file->position >= file->output->size ? GF_TRUE : GF_FALSE;
}

static GF_FileIO *output_open(GF_FileIO *io, const char *url, const char *mode, GF_Err *error);

static GF_FileIO *output_file_new(GPAC_RS_Output *output, const char *name)
{
    GPAC_RS_OutputFile *file;
    GF_SAFEALLOC(file, GPAC_RS_OutputFile);
    if (!file) {
        output_fail(output, GF_OUT_OF_MEM);
        return NULL;
    }
    file->output = output;
    file->io = gf_fileio_new((char *) name, file, output_open, output_seek,
        output_read, output_write, output_tell, output_eof, NULL);
    if (!file->io) {
        output_fail(output, GF_OUT_OF_MEM);
        gf_free(file);
        return NULL;
    }
    gf_fileio_tag_main_thread(file->io);
    file->next = output->files;
    output->files = file;
    return file->io;
}

static GF_FileIO *output_open(GF_FileIO *io, const char *url, const char *mode, GF_Err *error)
{
    GPAC_RS_OutputFile *file = gf_fileio_get_udta(io);
    GPAC_RS_Output *output = file->output;
    const char *name = gf_fileio_resource_url(io);
    GF_FileIO *opened;
    *error = GF_OK;
    /* Objects, including never-opened factories, are owned until session
       teardown. Closing/unref cannot destroy callback state during finalizers. */
    if (!strcmp(mode, "close")) return NULL;
    if (!strcmp(mode, "ref") || !strcmp(mode, "unref")) return io;
    if (!strcmp(mode, "probe")) {
        *error = url && (!strcmp(url, name) || !strcmp(url, gf_fileio_url(io)))
            ? GF_OK : GF_URL_ERROR;
        return NULL;
    }
    if (output->error) {
        *error = output->error;
        return NULL;
    }
    if (!url || (strcmp(url, name) && strcmp(url, gf_fileio_url(io)))) {
        *error = output_fail(output, GF_NOT_SUPPORTED);
        return NULL;
    }
    if (!strcmp(mode, "url")) return io;
    if (mode[0] != 'w' && mode[0] != 'r' && mode[0] != 'a') {
        *error = output_fail(output, GF_NOT_SUPPORTED);
        return NULL;
    }
    opened = output_file_new(output, name);
    if (!opened) {
        *error = output->error;
        return NULL;
    }
    file = gf_fileio_get_udta(opened);
    if (mode[0] == 'w') output->size = 0;
    file->append = mode[0] == 'a' ? GF_TRUE : GF_FALSE;
    if (file->append) file->position = output->size;
    return opened;
}

void *gpac_rs_load_output(void *session, const char *name, size_t limit,
    void **capture, int32_t *error)
{
    GPAC_RS_Output *output;
    GF_FileIO *io;
    GF_SAFEALLOC(output, GPAC_RS_Output);
    *capture = output;
    if (!output) {
        *error = GF_OUT_OF_MEM;
        return NULL;
    }
    output->limit = limit;
    io = output_file_new(output, name);
    if (!io) {
        *error = output->error;
        return NULL;
    }
    return gpac_rs_load(session, 1, gf_fileio_url(io), error);
}

/* Normalize only the capture limit to 1; retain other numeric GPAC errors. */
int32_t gpac_rs_output_status(void *capture)
{
    GPAC_RS_Output *output = capture;
    return output->error == GF_BUFFER_TOO_SMALL ? 1 : output->error;
}

const uint8_t *gpac_rs_output_data(void *capture, size_t *size)
{
    GPAC_RS_Output *output = capture;
    *size = output->size;
    return output->data;
}

void gpac_rs_output_del(void *capture)
{
    GPAC_RS_Output *output = capture;
    while (output->files) {
        GPAC_RS_OutputFile *file = output->files;
        output->files = file->next;
        gf_fileio_del(file->io);
        gf_free(file);
    }
    gf_free(output->data);
    gf_free(output);
}
