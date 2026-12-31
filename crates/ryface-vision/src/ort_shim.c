#include <onnxruntime_c_api.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    const OrtApi *api;
    OrtSession *session;
    OrtMemoryInfo *mem_info;
    char *input_name;
    size_t num_outputs;
    char **output_names;
} ryface_ort_session;

static pthread_once_t g_env_once = PTHREAD_ONCE_INIT;
static const OrtApi *g_api = NULL;
static OrtEnv *g_env = NULL;
static char g_env_err[256] = {0};

static void init_env_once(void) {
    const OrtApiBase *base = OrtGetApiBase();
    if (!base) {
        snprintf(g_env_err, sizeof(g_env_err), "OrtGetApiBase returned NULL");
        return;
    }
    g_api = base->GetApi(ORT_API_VERSION);
    if (!g_api) {
        snprintf(g_env_err, sizeof(g_env_err), "GetApi(%d) returned NULL", ORT_API_VERSION);
        return;
    }
    OrtStatus *st = g_api->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "ryface", &g_env);
    if (st) {
        snprintf(g_env_err, sizeof(g_env_err), "%s", g_api->GetErrorMessage(st));
        g_api->ReleaseStatus(st);
        g_env = NULL;
    }
}

static int fail_status(const OrtApi *api, OrtStatus *st, char *err, size_t err_cap) {
    if (!st) {
        return 0;
    }
    if (err && err_cap > 0) {
        snprintf(err, err_cap, "%s", api->GetErrorMessage(st));
    }
    api->ReleaseStatus(st);
    return -1;
}

void ryface_ort_session_free(ryface_ort_session *s) {
    if (!s) {
        return;
    }
    OrtAllocator *alloc = NULL;
    if (s->api) {
        OrtStatus *alloc_st = s->api->GetAllocatorWithDefaultOptions(&alloc);
        if (alloc_st) {
            s->api->ReleaseStatus(alloc_st);
            alloc = NULL;
        }
    }
    if (alloc) {
        if (s->input_name) {
            alloc->Free(alloc, s->input_name);
        }
        if (s->output_names) {
            for (size_t i = 0; i < s->num_outputs; i++) {
                if (s->output_names[i]) {
                    alloc->Free(alloc, s->output_names[i]);
                }
            }
        }
    }
    free(s->output_names);
    if (s->mem_info && s->api) {
        s->api->ReleaseMemoryInfo(s->mem_info);
    }
    if (s->session && s->api) {
        s->api->ReleaseSession(s->session);
    }
    free(s);
}

ryface_ort_session *ryface_ort_session_new(
    const void *model_data,
    size_t model_len,
    int intra_threads,
    char *err,
    size_t err_cap
) {
    if (!model_data || model_len == 0) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "empty ONNX model buffer");
        }
        return NULL;
    }
    if (intra_threads < 1) {
        intra_threads = 1;
    }

    pthread_once(&g_env_once, init_env_once);
    if (!g_api || !g_env) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "%s", g_env_err[0] ? g_env_err : "ORT env init failed");
        }
        return NULL;
    }

    const OrtApi *api = g_api;
    OrtSessionOptions *opts = NULL;
    if (fail_status(api, api->CreateSessionOptions(&opts), err, err_cap)) {
        return NULL;
    }

    ryface_ort_session *s = calloc(1, sizeof(ryface_ort_session));
    if (!s) {
        api->ReleaseSessionOptions(opts);
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "out of memory");
        }
        return NULL;
    }
    s->api = api;

    if (fail_status(api, api->SetIntraOpNumThreads(opts, intra_threads), err, err_cap) ||
        fail_status(api, api->SetInterOpNumThreads(opts, 1), err, err_cap) ||
        fail_status(api, api->SetSessionGraphOptimizationLevel(opts, ORT_ENABLE_ALL), err, err_cap) ||
        fail_status(api, api->CreateSessionFromArray(g_env, model_data, model_len, opts, &s->session), err, err_cap)) {
        api->ReleaseSessionOptions(opts);
        ryface_ort_session_free(s);
        return NULL;
    }
    api->ReleaseSessionOptions(opts);

    OrtAllocator *alloc = NULL;
    size_t num_inputs = 0;
    if (fail_status(api, api->GetAllocatorWithDefaultOptions(&alloc), err, err_cap) ||
        fail_status(api, api->SessionGetInputCount(s->session, &num_inputs), err, err_cap)) {
        ryface_ort_session_free(s);
        return NULL;
    }
    if (num_inputs != 1) {
        ryface_ort_session_free(s);
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "expected 1 model input, got %zu", num_inputs);
        }
        return NULL;
    }
    if (fail_status(api, api->SessionGetInputName(s->session, 0, alloc, &s->input_name), err, err_cap) ||
        fail_status(api, api->SessionGetOutputCount(s->session, &s->num_outputs), err, err_cap) ||
        fail_status(api, api->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &s->mem_info), err, err_cap)) {
        ryface_ort_session_free(s);
        return NULL;
    }

    s->output_names = calloc(s->num_outputs ? s->num_outputs : 1, sizeof(char *));
    if (!s->output_names) {
        ryface_ort_session_free(s);
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "out of memory");
        }
        return NULL;
    }
    for (size_t i = 0; i < s->num_outputs; i++) {
        if (fail_status(api, api->SessionGetOutputName(s->session, i, alloc, &s->output_names[i]), err, err_cap)) {
            ryface_ort_session_free(s);
            return NULL;
        }
    }
    return s;
}

size_t ryface_ort_session_output_count(const ryface_ort_session *s) {
    return s ? s->num_outputs : 0;
}

void ryface_ort_free_outputs(float **out_ptrs, size_t count) {
    if (!out_ptrs) {
        return;
    }
    for (size_t i = 0; i < count; i++) {
        free(out_ptrs[i]);
        out_ptrs[i] = NULL;
    }
}

int ryface_ort_session_run(
    const ryface_ort_session *s,
    const float *in_data,
    size_t in_elems,
    const int64_t *in_shape,
    size_t in_rank,
    float **out_ptrs,
    size_t *out_lens,
    size_t max_outs,
    char *err,
    size_t err_cap
) {
    if (!s || !s->session || !s->api) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "invalid ORT session");
        }
        return -1;
    }
    if (in_elems > SIZE_MAX / sizeof(float) || (in_elems > 0 && !in_data) || (in_rank > 0 && !in_shape)) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "invalid input tensor buffer or shape");
        }
        return -1;
    }
    if (s->num_outputs > max_outs) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "model has %zu outputs, buffer holds %zu", s->num_outputs, max_outs);
        }
        return -1;
    }
    if (s->num_outputs > 0 && (!out_ptrs || !out_lens)) {
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "invalid output buffer pointers");
        }
        return -1;
    }
    for (size_t i = 0; i < s->num_outputs; i++) {
        out_ptrs[i] = NULL;
        out_lens[i] = 0;
    }

    const OrtApi *api = s->api;
    OrtValue *in_tensor = NULL;
    if (fail_status(
            api,
            api->CreateTensorWithDataAsOrtValue(
                s->mem_info,
                (void *)in_data,
                in_elems * sizeof(float),
                in_shape,
                in_rank,
                ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                &in_tensor
            ),
            err,
            err_cap
        )) {
        return -1;
    }

    OrtValue **out_vals = calloc(s->num_outputs ? s->num_outputs : 1, sizeof(OrtValue *));
    if (!out_vals) {
        api->ReleaseValue(in_tensor);
        if (err && err_cap > 0) {
            snprintf(err, err_cap, "out of memory");
        }
        return -1;
    }

    const char *in_names[1] = { s->input_name };
    int rc = 0;
    if (fail_status(
            api,
            api->Run(
                s->session,
                NULL,
                in_names,
                (const OrtValue *const *)&in_tensor,
                1,
                (const char *const *)s->output_names,
                s->num_outputs,
                out_vals
            ),
            err,
            err_cap
        )) {
        rc = -1;
        goto cleanup;
    }

    for (size_t i = 0; i < s->num_outputs; i++) {
        OrtTensorTypeAndShapeInfo *info = NULL;
        ONNXTensorElementDataType elem_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_UNDEFINED;
        size_t elem_count = 0;
        float *src = NULL;
        if (!out_vals[i]) {
            if (err && err_cap > 0) {
                snprintf(err, err_cap, "model output %zu is NULL", i);
            }
            rc = -1;
            goto cleanup;
        }
        if (fail_status(api, api->GetTensorTypeAndShape(out_vals[i], &info), err, err_cap)) {
            rc = -1;
            goto cleanup;
        }
        OrtStatus *type_st = api->GetTensorElementType(info, &elem_type);
        OrtStatus *cnt_st = type_st ? NULL : api->GetTensorShapeElementCount(info, &elem_count);
        api->ReleaseTensorTypeAndShapeInfo(info);
        if (fail_status(api, type_st, err, err_cap) || fail_status(api, cnt_st, err, err_cap)) {
            rc = -1;
            goto cleanup;
        }
        if (elem_type != ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT) {
            if (err && err_cap > 0) {
                snprintf(err, err_cap, "model output %zu is not float32 (type %d)", i, (int)elem_type);
            }
            rc = -1;
            goto cleanup;
        }
        if (elem_count > SIZE_MAX / sizeof(float)) {
            if (err && err_cap > 0) {
                snprintf(err, err_cap, "model output %zu size overflow", i);
            }
            rc = -1;
            goto cleanup;
        }
        if (fail_status(api, api->GetTensorMutableData(out_vals[i], (void **)&src), err, err_cap)) {
            rc = -1;
            goto cleanup;
        }
        if (elem_count > 0 && !src) {
            if (err && err_cap > 0) {
                snprintf(err, err_cap, "model output %zu data pointer is NULL", i);
            }
            rc = -1;
            goto cleanup;
        }
        float *copy = malloc((elem_count ? elem_count : 1) * sizeof(float));
        if (!copy) {
            if (err && err_cap > 0) {
                snprintf(err, err_cap, "out of memory");
            }
            rc = -1;
            goto cleanup;
        }
        if (elem_count > 0) {
            memcpy(copy, src, elem_count * sizeof(float));
        }
        out_ptrs[i] = copy;
        out_lens[i] = elem_count;
    }

cleanup:
    for (size_t i = 0; i < s->num_outputs; i++) {
        if (out_vals[i]) {
            api->ReleaseValue(out_vals[i]);
        }
    }
    free(out_vals);
    api->ReleaseValue(in_tensor);
    if (rc != 0) {
        ryface_ort_free_outputs(out_ptrs, s->num_outputs);
    }
    return rc;
}
