/* Keep GPAC enums and public layouts on the C side of this private boundary. */
#include <gpac/filters.h>
#include <gpac/version.h>
#include <stdint.h>

int32_t gpac_rs_init(const char *temp_directory)
{
    GF_Err e = gf_sys_init(GF_MemTrackerNone, "0");
    if (e != GF_OK) return e;
    if (temp_directory) {
        /* The option owns a copy, shared by this runtime's native sessions.
           This is separate from the download cache and is not a sandbox. */
        e = gf_opts_set_key("core", "tmp", temp_directory);
        if (e != GF_OK) gf_sys_close();
    }
    return e;
}

void gpac_rs_close(void)
{
    gf_sys_close();
}

const char *gpac_rs_version(void)
{
    return gf_gpac_version();
}

const char *gpac_rs_error(int32_t code)
{
    return gf_error_to_string((GF_Err) code);
}

void *gpac_rs_session_new(void)
{
    /* No extra scheduler threads, no implicit links, strict PID linking.
       Non-blocking here means stepped scheduling, not asynchronous I/O. */
    return gf_fs_new(0, GF_FS_SCHEDULER_LOCK_FREE,
        GF_FS_FLAG_NON_BLOCKING | GF_FS_FLAG_NO_IMPLICIT | GF_FS_FLAG_FULL_LINK,
        NULL);
}

void gpac_rs_session_del(void *session)
{
    gf_fs_del(session);
}

void *gpac_rs_load(void *session, int32_t kind, const char *spec, int32_t *error)
{
    GF_Err e = GF_OK;
    GF_Filter *filter;
    /* Some native URL parsing temporarily writes through const char pointers.
       Never let it mutate memory borrowed from Rust's CString. */
    char *copy = gf_strdup(spec);
    if (!copy) {
        *error = GF_OUT_OF_MEM;
        return NULL;
    }
    if (kind == 0)
        filter = gf_fs_load_source(session, copy, NULL, NULL, &e);
    else if (kind == 1)
        filter = gf_fs_load_destination(session, copy, NULL, NULL, &e);
    else
        filter = gf_fs_load_filter(session, copy, &e);
    gf_free(copy);
    *error = (!filter && e == GF_OK) ? GF_SERVICE_ERROR : e;
    return filter;
}

void *gpac_rs_load_bytes(void *session, const uint8_t *data, uint32_t size,
    void **input, int32_t *error)
{
    /* The constructor opens an owner reference. Keep it even if source loading
       fails: partial filters must be destroyed before this reference closes.
       Subsequent opens get independent cursors over the same borrowed bytes. */
    GF_FileIO *io = gf_fileio_from_mem("memory", data, size);
    *input = io;
    if (!io) {
        *error = GF_OUT_OF_MEM;
        return NULL;
    }
    return gpac_rs_load(session, 0, gf_fileio_url(io), error);
}

void gpac_rs_input_close(void *input)
{
    /* Final close destroys the owner object; do not call gf_fileio_del too. */
    gf_fclose((FILE *) input);
}

int32_t gpac_rs_connect(void *source, void *destination)
{
    return gf_filter_set_source(destination, source, NULL);
}

/* Normalize only this operation's control codes: 0 = pending, 1 = complete.
   Errors recorded outside gf_fs_run must not disappear behind a final EOS. */
int32_t gpac_rs_step(void *session)
{
    GF_Err run = gf_fs_run(session);
    GF_Err connect = gf_fs_get_last_connect_error(session);
    GF_Err process = gf_fs_get_last_process_error(session);
    if (connect < 0) return connect;
    if (process < 0) return process;
    if (run == GF_EOS) return 1;
    /* Match GPAC's own stepped runner: single-thread non-blocking sessions
       can drain the queue without setting gf_fs_run's status to GF_EOS. */
    if (run == GF_OK) return gf_fs_is_last_task(session) ? 1 : 0;
    if (run == GF_NOT_READY) return 0;
    return run < 0 ? run : GF_SERVICE_ERROR;
}

int32_t gpac_rs_cancel(void *session)
{
    return gf_fs_abort(session, GF_FS_FLUSH_NONE);
}
