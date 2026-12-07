#include <assert.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <fcntl.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
#else
#include <windows.h>
#endif
#include "ffier_test.h"

static int test_count = 0;
#define RUN_TEST(fn) do { \
    printf("  %s ... ", #fn); \
    fn(); \
    printf("ok\n"); \
    test_count++; \
} while (0)

/* Helper: compare FtStr to C string literal */
static void assert_ft_str_eq(FtStr s, const char* expected) {
    assert(s.len == strlen(expected));
    assert(memcmp(s.data, expected, s.len) == 0);
}

/* ===================================================================== */
/* Fixed-layout value structs                                            */
/* ===================================================================== */

void value_struct_inline_and_by_pointer(void) {
    FtInputEvent event = ft_event_make(FT_LOG_LEVEL_WARN, 42);
    assert(event.sequence == 42);
    assert(event.level == FT_LOG_LEVEL_WARN);
    assert(event.payload.code == 0);
    assert(ft_event_sequence(event) == 42);
    assert(ft_event_payload_code(&event) == 0);
    ft_event_bump_payload_code(&event);
    assert(ft_event_payload_code(&event) == 1);
}

/* Fixed-size array fields: the header spells them `int32_t values[2]`, and the
 * struct's size and layout must match the Rust definition byte for byte. */
void value_struct_array_fields(void) {
    FtArrayBundle bundle = ft_array_bundle_make(10, 20);
    assert(bundle.values[0] == 10);
    assert(bundle.values[1] == 20);
    assert(bundle.tag == 7);
    assert(bundle.name[0] == 1 && bundle.name[1] == 2 && bundle.name[2] == 3);

    /* 2 * int32 (8) + u8 (1) + 3 * u8 (3), rounded up to the int32 alignment. */
    assert(sizeof(FtArrayBundle) == 12);
    assert(_Alignof(FtArrayBundle) == 4);
    assert(sizeof(FtPayloadPair) == 20);

    assert(ft_array_bundle_sum(bundle) == 37);

    /* An array of nested value structs. */
    FtPayloadPair pair = ft_payload_pair_make(5, 9);
    assert(pair.count == 2);
    assert(pair.payloads[0].code == 5);
    assert(pair.payloads[1].code == 9);
    assert(pair.payloads[1].weight == 2.0f);
    assert(ft_payload_pair_sum(&pair) == 16);
}

/* A lifetime-bearing value struct with an array of borrowed fds. The lifetime
 * is the caller's borrow contract; C sees `int fds[4]`. */
#ifndef _WIN32
void value_struct_lifetime_array_of_fds(void) {
    FtBorrowedFdBundle bundle = ft_borrowed_fd_bundle_make();
    assert(bundle.count == 2);
    assert(bundle.fds[0] == STDIN_FILENO);
    assert(bundle.fds[1] == STDOUT_FILENO);
    assert(bundle.fds[2] == STDIN_FILENO);
    assert(bundle.fds[3] == STDOUT_FILENO);
    assert(ft_borrowed_fd_bundle_first(&bundle) == STDIN_FILENO);

    /* 4 * int + u32, no padding needed. */
    assert(sizeof(FtBorrowedFdBundle) == 20);
}
#endif

/* A slice of value structs is pointer plus length, exactly like a primitive
 * slice: the elements cross by value, so nothing is converted per element. */
void value_struct_slice(void) {
    FtInputEvent events[2] = {
        ft_event_make(FT_LOG_LEVEL_WARN, 11),
        ft_event_make(FT_LOG_LEVEL_INFO, 31),
    };
    assert(ft_slider_event_sequence_sum(&events[0], 2) == 42);
    assert(ft_slider_event_sequence_sum(&events[0], 0) == 0);

    FtEventPayload payloads[2] = {{5, 1.0f}, {9, 2.0f}};
    assert(ft_slider_payload_code_sum(&payloads[0], 2) == 14);
}

/* Exported constants are header-only macros. */
void exported_constants(void) {
    static_assert(FT_MAX_WIDGETS == 64U, "u32");
    static_assert(FT_MIN_TEMPERATURE == -273, "i32");
    static_assert(FT_BUFFER_SIZE == 4096ULL, "usize");
    static_assert(FT_BASE_OFFSET == -8, "isize");
    static_assert(FT_BIG_LIMIT == UINT64_MAX, "u64");
    static_assert(FT_I64_FLOOR == INT64_MIN, "i64 minimum");
    static_assert(FT_VERBOSE_BY_DEFAULT, "bool");
    assert(FT_SCALE_FACTOR > 0.12345678 && FT_SCALE_FACTOR < 0.12345679);
    assert(FT_HALF == -0.5f);
    assert(FT_UNIT_SCALE == 1.0);
    assert(FT_MAX_SAFE_INTEGER == 9007199254740991.0);
    static_assert(FT_OPTIONAL_LIMIT == 9U, "cfg-gated u32");
    assert(strcmp(FT_GREETING, "hello \"ffier\"\n\\ \xc3\xa9? 12") == 0);
}

/* An enum or bitflags slice crosses as its integer representation. */
void value_slice_of_enums_and_bitflags(void) {
    const uint32_t levels[3] = { FT_LOG_LEVEL_OFF, FT_LOG_LEVEL_WARN, FT_LOG_LEVEL_TRACE };
    assert(ft_count_enabled_levels(levels, 3) == 2);
    assert(ft_count_enabled_levels(NULL, 0) == 0);
    const uint32_t flags[2] = { FT_PERMISSIONS_READ, FT_PERMISSIONS_WRITE | FT_PERMISSIONS_DELETE };
    assert(ft_union_permissions(flags, 2)
           == (FT_PERMISSIONS_READ | FT_PERMISSIONS_WRITE | FT_PERMISSIONS_DELETE));
}

static uint32_t test_take_levels(void* self_data, const uint32_t* levels, size_t levels_len) {
    (void)self_data;
    uint32_t sum = 0;
    for (size_t i = 0; i < levels_len; i++) {
        sum += levels[i];
    }
    return sum;
}

static const FtLevelSinkVtable g_level_sink_vtable = FT_VTABLE(FtLevelSinkVtable,
    .take_levels = test_take_levels,
);

/* The library lowers a value slice it received back to C for a callback. */
void value_slice_reaches_a_c_callback(void) {
    FtLevelSink sink = ft_vtable_handle_new(FT_LEVEL_SINK_TYPE_TAG, &g_level_sink_vtable, NULL);
    const uint32_t levels[2] = { FT_LOG_LEVEL_WARN, FT_LOG_LEVEL_TRACE };
    assert(ft_feed_levels(sink, levels, 2) == FT_LOG_LEVEL_WARN + FT_LOG_LEVEL_TRACE);
}

/* A borrowed fixed-size array parameter decays to a pointer in C, so a plain
 * array argument is what the declaration `const int32_t values[2]`
 * expects. */
void fixed_array_parameter(void) {
    int32_t values[2] = {3, 4};
    assert(ft_array_sum_fixed(&values[0]) == 7);

    int32_t mutable_values[2] = {1, 1};
    ft_array_double_fixed(&mutable_values[0]);
    assert(mutable_values[0] == 2);
    assert(mutable_values[1] == 2);
}

void value_struct_result_return(void) {
    FtEventPayload payload;
    FtError err = NULL;
    assert(ft_event_checked(7, &payload, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(payload.code == 7);

    assert(ft_event_checked(0, &payload, &err) != FT_RESULT_SUCCESS);
    assert(err != NULL);
    ft_error_destroy(err);
}

/* Result<Option<ValueStruct>, E>: presence flag, value, then error out-param.
 * None must leave the value untouched; errors must leave both success
 * outputs untouched. */
void value_struct_optional_return(void) {
    FtFixedSource source = ft_fixed_source_new();

    FtInputEvent event = {0};
    bool is_some = false;
    FtError err = NULL;
    assert(ft_fixed_source_peek_sample(source, &is_some, &event, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(is_some);
    assert(event.sequence == 7);
    assert(event.payload.code == 11);
    assert(event.level == FT_LOG_LEVEL_WARN);

    /* None: the flag clears and the value buffer is left alone. */
    FtInputEvent untouched = {0};
    untouched.sequence = 999;
    is_some = true;
    assert(ft_fixed_source_peek_sample(source, &is_some, &untouched, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(!is_some);
    assert(untouched.sequence == 999);

    /* Error: neither success output is written. */
    is_some = true;
    untouched.sequence = 999;
    assert(ft_fixed_source_peek_sample(source, &is_some, &untouched, &err) != FT_RESULT_SUCCESS);
    assert(err != NULL);
    assert(is_some);
    assert(untouched.sequence == 999);
    ft_error_destroy(err);

    ft_fixed_source_destroy(source);
}

/* A null err_out is a valid caller choice: the caller only wants the status
 * code. FixedSource is a Rust implementor, so its failure path goes through the
 * library's dispatch. Valgrind proves the library does not allocate an error
 * handle it could never hand over. */
void null_err_out_is_a_valid_caller_choice(void) {
    FtFixedSource source = ft_fixed_source_new();
    FtInputEvent event = {0};
    bool is_some = false;

    /* Drain the two successful steps. */
    assert(ft_fixed_source_peek_sample(source, &is_some, &event, NULL) == FT_RESULT_SUCCESS);
    assert(is_some);
    assert(ft_fixed_source_peek_sample(source, &is_some, &event, NULL) == FT_RESULT_SUCCESS);
    assert(!is_some);

    /* Third step fails. Passing NULL must still report the code, without
     * materializing an error handle. Valgrind proves nothing leaks. */
    is_some = true;
    assert(ft_fixed_source_peek_sample(source, &is_some, &event, NULL) != FT_RESULT_SUCCESS);
    assert(is_some);

    ft_fixed_source_destroy(source);
}

/* Nullable borrowed value structs: NULL means None. */
void value_struct_optional_pointer_params(void) {
    FtInputEvent sample = {0};
    sample.payload.code = 17;

    assert(ft_sample_optional_code(&sample) == 17);
    assert(ft_sample_optional_code(NULL) == UINT32_MAX);

    /* &mut variant: writes when present, tolerant of NULL. */
    ft_sample_bump_optional(&sample);
    assert(sample.payload.code == 18);
    ft_sample_bump_optional(NULL);
    assert(sample.payload.code == 18);
}

/* Plain Option<ValueStruct>: presence is the return value, the value is
 * written only when present. */
void value_struct_plain_option_return(void) {
    FtInputEvent sample = {0};
    sample.sequence = 999;

    assert(ft_sample_optional(1, &sample));
    assert(sample.sequence == 9);
    assert(sample.payload.code == 6);
    assert(sample.level == FT_LOG_LEVEL_DEBUG);

    /* Absent: the flag is false and the buffer is left alone. */
    FtInputEvent untouched = {0};
    untouched.sequence = 999;
    assert(!ft_sample_optional(0, &untouched));
    assert(untouched.sequence == 999);
}

/* Result<ValueStruct, E>: no presence flag, out-param written on success only. */
void value_struct_result_return_only(void) {
    FtEventPayload payload = {0};
    FtError err = NULL;

    assert(ft_event_checked(7, &payload, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(payload.code == 7);

    payload.code = 999;
    assert(ft_event_checked(0, &payload, &err) != FT_RESULT_SUCCESS);
    assert(err != NULL);
    assert(payload.code == 999);
    ft_error_destroy(err);

    /* NULL err_out is valid: the caller gets the code and drops the error
     * handle inside the library, without leaking. */
    assert(ft_event_checked(0, &payload, NULL) != FT_RESULT_SUCCESS);
}

/* Free function with the same shape: proves the signature is identical. */
void value_struct_optional_return_free_function(void) {
    FtInputEvent sample = {0};
    bool is_some = false;
    FtError err = NULL;

    assert(ft_sample_at(0, &is_some, &sample, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(is_some);
    assert(sample.sequence == 3);
    assert(sample.payload.code == 5);

    sample.sequence = 999;
    is_some = true;
    assert(ft_sample_at(1, &is_some, &sample, &err) == FT_RESULT_SUCCESS);
    assert(err == NULL);
    assert(!is_some);
    assert(sample.sequence == 999);

    is_some = true;
    sample.sequence = 999;
    assert(ft_sample_at(2, &is_some, &sample, &err) != FT_RESULT_SUCCESS);
    assert(err != NULL);
    assert(is_some);
    assert(sample.sequence == 999);
    ft_error_destroy(err);
}

void value_struct_inline_field_of_struct(void) {
    /* Nested value struct used as an inline field. */
    FtInputEvent event = {0};
    event.payload.code = 11;
    event.payload.weight = 2.5f;
    assert(ft_event_payload_code(&event) == 11);
    ft_event_bump_payload_code(&event);
    assert(event.payload.code == 12);
}

/* ===================================================================== */
/* Constructor patterns                                                  */
/* ===================================================================== */

void static_method_returning_self(void) {
    FtWidget w = ft_widget_new();
    assert(w != NULL);
    assert(ft_widget_get_count(w) == 0);
    ft_widget_destroy(w);
}

void static_method_returning_self_with_str_param(void) {
    FtWidget w = ft_widget_with_name(FT_STR("hello"));
    assert(w != NULL);
    assert_ft_str_eq(ft_widget_name(w), "hello");
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Receiver patterns                                                     */
/* ===================================================================== */

void immutable_ref_method_returning_primitive(void) {
    FtWidget w = ft_widget_new();
    assert(ft_widget_get_count(w) == 0);
    ft_widget_destroy(w);
}

void mutable_ref_method_void_return(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 42);
    assert(ft_widget_get_count(w) == 42);
    ft_widget_destroy(w);
}

void by_value_method_void_return(void) {
    FtWidget w = ft_widget_new();
    ft_widget_consume(w);
    /* w is consumed — no destroy needed */
}

/* ===================================================================== */
/* Primitive param/return types                                          */
/* ===================================================================== */

void method_returning_bool(void) {
    FtWidget w = ft_widget_new();
    assert(ft_widget_is_active(w) == true);
    ft_widget_destroy(w);
}

void method_with_i64_param_returning_i64(void) {
    FtWidget w = ft_widget_new();
    assert(ft_widget_negate(w, 42) == -42);
    assert(ft_widget_negate(w, -100) == 100);
    assert(ft_widget_negate(w, 0) == 0);
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* String/bytes returns                                                  */
/* ===================================================================== */

void method_returning_str(void) {
    FtWidget w = ft_widget_new();
    assert_ft_str_eq(ft_widget_name(w), "widget");
    ft_widget_destroy(w);
}

void method_returning_bytes(void) {
    FtWidget w = ft_widget_with_name(FT_STR("abc"));
    FtBytes b = ft_widget_data(w);
    assert(b.len == 3);
    assert(b.data[0] == 'a');
    assert(b.data[1] == 'b');
    assert(b.data[2] == 'c');
    ft_widget_destroy(w);
}

void method_with_str_param_returning_str(void) {
    FtWidget w = ft_widget_new();
    assert_ft_str_eq(ft_widget_echo(w, FT_STR("ping")), "ping");
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Str slice param                                                       */
/* ===================================================================== */

void method_with_str_slice_param(void) {
    FtWidget w = ft_widget_new();
    FtStr tags[] = { FT_STR("alpha"), FT_STR("beta"), FT_STR("gamma") };
    ft_widget_set_tags(w, tags, 3);
    assert_ft_str_eq(ft_widget_tags_joined(w), "alpha,beta,gamma");
    ft_widget_set_tags(w, NULL, 0);
    assert(ft_widget_tags_joined(w).len == 0);
    ft_widget_destroy(w);
}

void method_with_bytes_param(void) {
    FtWidget w = ft_widget_new();
    uint8_t data[] = { 10, 20, 30, 40 };
    assert(ft_widget_sum_bytes(w, FT_BYTES(data)) == 100);
    ft_widget_destroy(w);
}

void method_with_mutable_bytes_param(void) {
    FtWidget w = ft_widget_new();

    uint8_t data[] = { 0xa5, 0xa5, 0xa5, 0xa5 };
    FtBytesMut written = ft_widget_fill_bytes(w, (FtBytesMut){ .data = data, .len = sizeof(data) });
    assert(written.data == data && written.len == 3);
    assert(data[0] == 1 && data[1] == 2 && data[2] == 3 && data[3] == 0xa5);

    /* A zero-length buffer may use a null pointer. */
    written = ft_widget_fill_bytes(w, (FtBytesMut){ .data = NULL, .len = 0 });
    assert(written.len == 0);

    uint8_t counted[] = { 0xa5, 0xa5, 0xa5, 0xa5 };
    uint8_t count = 0;
    assert(ft_widget_fill_bytes_count(w, (FtBytesMut){ .data = counted, .len = sizeof(counted) }, &count, NULL)
           == FT_RESULT_SUCCESS);
    assert(count == 3);
    assert(counted[0] == 1 && counted[1] == 2 && counted[2] == 3 && counted[3] == 0xa5);

    ft_widget_destroy(w);
}

void method_with_path_param(void) {
    FtWidget w = ft_widget_new();

    /* FT_PATH builds a path from a NUL-terminated string. On Unix the length
       is the byte count: no UTF-8 validation and no platform string convert. */
    assert(ft_widget_describe_path(w, FT_PATH("/tmp/x")) == 6);

    /* UTF-8 is valid on every platform; a multibyte character counts as its
       encoded bytes, not as one character. */
    assert(ft_widget_describe_path(w, FT_PATH("\xc3\xa4")) == 2);
    assert(ft_widget_describe_path(w, FT_PATH("")) == 0);

    /* A path that is not NUL-terminated needs a compound literal instead. */
    static const uint8_t raw[] = { '/', 'a', 'b' };
    assert(ft_widget_describe_path(w, (FtPath){ .data = raw, .len = 3 }) == 3);

    ft_widget_destroy(w);
}

void method_with_optional_path_param(void) {
    FtWidget w = ft_widget_new();

    /* An optional path uses the same FtPath typedef as a required one. A null
       data pointer encodes None; any non-null pointer encodes Some. */
    assert(ft_widget_describe_optional_path(w, FT_PATH("/tmp/x")) == 6);
    assert(ft_widget_describe_optional_path(w, FT_PATH("")) == 0);
    assert(ft_widget_describe_optional_path(w, (FtPath){ .data = NULL, .len = 0 }) == SIZE_MAX);

    ft_widget_destroy(w);
}

/* ===================================================================== */
/* File descriptor params                                                */
/* ===================================================================== */

#ifndef _WIN32
void method_with_borrowed_fd_param(void) {
    FtWidget w = ft_widget_new();
    /* stdin is fd 0 */
    int fd_num = ft_widget_fd_number(w, STDIN_FILENO);
    assert(fd_num == STDIN_FILENO);
    ft_widget_destroy(w);
}
#endif

#ifndef _WIN32
void method_with_borrowed_fd_returning_owned_fd(void) {
    FtWidget w = ft_widget_new();
    /* dup stdout */
    int new_fd = ft_widget_dup_fd(w, STDOUT_FILENO);
    assert(new_fd >= 0);
    assert(new_fd != STDOUT_FILENO);
    close(new_fd);
    ft_widget_destroy(w);
}
#endif

/* ===================================================================== */
/* Result return patterns                                                */
/* ===================================================================== */

void method_returning_result_void_ok(void) {
    FtWidget w = ft_widget_new();
    FtResult r = ft_widget_validate(w, NULL);
    assert(r == FT_RESULT_SUCCESS);
    ft_widget_destroy(w);
}

void method_returning_result_void_err(void) {
    FtWidget w = ft_widget_new();
    FtResult r = ft_widget_fail_always(w, NULL);
    assert(r == FT_ERROR_TEST_CUSTOM_MESSAGE);
    ft_widget_destroy(w);
}

void method_returning_result_value_ok(void) {
    FtWidget w = ft_widget_new();
    int32_t result = -1;
    FtResult r = ft_widget_parse_count(w, FT_STR("hello"), &result, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(result == 5); /* len("hello") == 5 */
    ft_widget_destroy(w);
}

void method_returning_result_value_err(void) {
    FtWidget w = ft_widget_new();
    int32_t result = -1;
    FtResult r = ft_widget_parse_count(w, FT_STR("error"), &result, NULL);
    assert(r == FT_ERROR_TEST_NOT_FOUND);
    ft_widget_destroy(w);
}

void method_returning_result_str_ok(void) {
    FtWidget w = ft_widget_new();
    FtStr result = { 0 };
    FtResult r = ft_widget_describe(w, 0, &result, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert_ft_str_eq(result, "zero");
    ft_widget_destroy(w);
}

void method_returning_result_str_err(void) {
    FtWidget w = ft_widget_new();
    FtStr result = { 0 };
    FtResult r = ft_widget_describe(w, 99, &result, NULL);
    assert(r == FT_ERROR_TEST_NOT_FOUND);
    ft_widget_destroy(w);
}

void method_returning_result_handle_ok(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 7);
    /* GLib-style: handle returned directly, NULL on error */
    FtGadget g = ft_widget_try_create_gadget(w, true, NULL);
    assert(g != NULL);
    assert(ft_gadget_get(g) == 7);
    ft_gadget_destroy(g);
    ft_widget_destroy(w);
}

void method_returning_result_handle_err(void) {
    FtWidget w = ft_widget_new();
    FtError err = NULL;
    FtGadget g = ft_widget_try_create_gadget(w, false, &err);
    assert(g == NULL);
    assert(err != NULL);
    FtResult r = ft_error_result(err);
    assert(r == FT_ERROR_TEST_NOT_FOUND);
    ft_error_destroy(err);
    ft_widget_destroy(w);
}

void method_returning_result_fail_with_value(void) {
    FtWidget w = ft_widget_new();
    int32_t result = -1;
    FtResult r = ft_widget_fail_with_value(w, &result, NULL);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Handle as parameter                                                   */
/* ===================================================================== */

void method_with_borrowed_handle_param(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 10);
    FtGadget g = ft_widget_create_gadget(w);
    assert(ft_widget_read_gadget(w, g) == 10);
    ft_gadget_destroy(g);
    ft_widget_destroy(w);
}

void method_with_mutable_handle_param(void) {
    FtWidget w = ft_widget_new();
    FtGadget g = ft_widget_create_gadget(w);
    assert(ft_gadget_get(g) == 0);
    ft_widget_update_gadget(w, g, 99);
    assert(ft_gadget_get(g) == 99);
    ft_gadget_destroy(g);
    ft_widget_destroy(w);
}

void method_returning_handle(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 33);
    FtGadget g = ft_widget_create_gadget(w);
    assert(g != NULL);
    assert(ft_gadget_get(g) == 33);
    ft_gadget_destroy(g);
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Macro-generated exports                                               */
/* ===================================================================== */

/* A `$t:ty` capture reaches the proc macro as an invisible delimiter group.
   Both shapes must reach the C ABI with the real handle type rather than the
   capture's wrapper: the by-value capture consumes the handle, the one nested
   under `&` borrows it. */

void macro_generated_export_takes_handle_by_value(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 21);
    FtGadget g = ft_widget_create_gadget(w);
    assert(g != NULL);
    /* The generated export takes the handle by value, so it consumes it. */
    assert(ft_gadget_value(g) == 21);
    ft_widget_destroy(w);
}

void macro_generated_export_takes_handle_by_reference(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 34);
    FtGadget g = ft_widget_create_gadget(w);
    assert(g != NULL);
    assert(ft_gadget_ref_value(g) == 34);
    /* Borrowed, so the caller still owns and must destroy it. */
    assert(ft_gadget_get(g) == 34);
    ft_gadget_destroy(g);
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Builder pattern (by-value self -> Self)                               */
/* ===================================================================== */

void builder_method_returning_self(void) {
    FtConfig c = ft_config_new();
    c = ft_config_set_name(c, FT_STR("myconfig"));
    ft_config_set_size(&c, 42);
    assert_ft_str_eq(ft_config_get_name(c), "myconfig");
    assert(ft_config_get_size(c) == 42);
    ft_config_destroy(c);
}

void builder_method_returning_result_self_ok(void) {
    FtConfig c = ft_config_new();
    c = ft_config_set_name(c, FT_STR("valid"));
    FtResult r = ft_config_validated(&c, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert_ft_str_eq(ft_config_get_name(c), "valid");
    ft_config_destroy(c);
}

void builder_method_returning_result_self_err(void) {
    FtConfig c = ft_config_new();
    /* name is empty — validated() should fail */
    FtResult r = ft_config_validated(&c, NULL);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    assert(c == NULL);
}

void builder_consuming_self_returning_other_handle(void) {
    FtGizmoBuilder b = ft_gizmo_builder_new();
    ft_gizmo_builder_set_name(b, FT_STR("mygizmo"));
    ft_gizmo_builder_set_size(b, 100);
    /* build() consumes builder, returns Gizmo */
    FtGizmo g = ft_gizmo_builder_build(b);
    /* b is consumed — don't destroy */
    assert(g != NULL);
    assert_ft_str_eq(ft_gizmo_name(g), "mygizmo");
    assert(ft_gizmo_size(g) == 100);
    ft_gizmo_destroy(g);
}

void builder_consuming_self_returning_result_handle_ok(void) {
    FtGizmoBuilder b = ft_gizmo_builder_new();
    ft_gizmo_builder_set_name(b, FT_STR("valid"));
    ft_gizmo_builder_set_size(b, 50);
    /* GLib-style: handle returned directly */
    FtGizmo g = ft_gizmo_builder_try_build(b, NULL);
    /* b is consumed */
    assert(g != NULL);
    assert_ft_str_eq(ft_gizmo_name(g), "valid");
    assert(ft_gizmo_size(g) == 50);
    ft_gizmo_destroy(g);
}

void builder_consuming_self_returning_result_handle_err(void) {
    FtGizmoBuilder b = ft_gizmo_builder_new();
    /* name empty — try_build() should fail */
    FtError err = NULL;
    FtGizmo g = ft_gizmo_builder_try_build(b, &err);
    /* b is consumed */
    assert(g == NULL);
    assert(err != NULL);
    FtResult r = ft_error_result(err);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    ft_error_destroy(err);
}

/* ===================================================================== */
/* Error type FFI                                                        */
/* ===================================================================== */

void error_result_constants(void) {
    assert(FT_RESULT_SUCCESS == 0);
    /* Constants have baked-in type tags — nonzero */
    assert(FT_ERROR_TEST_NOT_FOUND != 0);
    assert(FT_ERROR_TEST_CUSTOM_MESSAGE != 0);
    assert(FT_ERROR_TEST_INVALID_INPUT != 0);
    /* Different variants have different values */
    assert(FT_ERROR_TEST_NOT_FOUND != FT_ERROR_TEST_CUSTOM_MESSAGE);
}

void error_name_custom_message(void) {
    FtWidget w = ft_widget_new();
    FtResult r = ft_widget_fail_always(w, NULL);
    assert(r == FT_ERROR_TEST_CUSTOM_MESSAGE);
    const char* msg = ft_result_name_cstr(r);
    assert(msg != NULL);
    assert(strcmp(msg, "CustomMessage") == 0);
    FtStr message = ft_result_message(r);
    assert(message.len == strlen("custom error message"));
    assert(memcmp(message.data, "custom error message", message.len) == 0);
    ft_widget_destroy(w);
}

void error_name_not_found(void) {
    FtWidget w = ft_widget_new();
    int32_t result;
    FtResult r = ft_widget_parse_count(w, FT_STR("error"), &result, NULL);
    assert(r == FT_ERROR_TEST_NOT_FOUND);
    const char* msg = ft_result_name_cstr(r);
    assert(msg != NULL);
    assert(strcmp(msg, "NotFound") == 0);
    FtStr message = ft_result_message(r);
    assert(message.len == strlen("NotFound"));
    assert(memcmp(message.data, "NotFound", message.len) == 0);
    ft_widget_destroy(w);
}

void error_name_success(void) {
    const char* msg = ft_result_name_cstr(FT_RESULT_SUCCESS);
    assert(msg != NULL);
    assert(strcmp(msg, "success") == 0);
}

/* Helper: PushStr callback that appends to a buffer */
struct push_str_buf {
    char data[256];
    size_t len;
};

static bool push_str_to_buf(void* self_data, FtStr s) {
    struct push_str_buf* buf = (struct push_str_buf*)self_data;
    if (buf->len + s.len < sizeof(buf->data)) {
        memcpy(buf->data + buf->len, s.data, s.len);
        buf->len += s.len;
    }
    return true;
}

/* Helper: construct a stack-local PushStr handle wrapping push_str_to_buf */
static void error_message_to_buf(FtError err, struct push_str_buf* buf) {
    buf->len = 0;
    FtPushStrVtable vtable = FT_VTABLE(FtPushStrVtable,
        .drop = NULL,
        .push = push_str_to_buf,
    );
    FtVtableHandle handle = FT_TEMP_OBJ(FT_PUSH_STR_TYPE_TAG, &vtable, buf);
    if (err == NULL) return; /* self-dispatch doesn't accept null handles */
    ft_error_message(err, &handle);
}

void error_handle_message_and_destroy(void) {
    FtWidget w = ft_widget_new();
    FtError err = NULL;
    FtResult r = ft_widget_fail_always(w, &err);
    assert(r != FT_RESULT_SUCCESS);
    assert(err != NULL);
    struct push_str_buf buf;
    error_message_to_buf(err, &buf);
    assert(buf.len > 0);
    assert(buf.len == strlen("custom error message"));
    assert(memcmp(buf.data, "custom error message", buf.len) == 0);
    ft_error_destroy(err);
    ft_widget_destroy(w);
}

void error_handle_null_safe(void) {
    ft_error_destroy(NULL); /* should not crash */
}

void error_factory_constructs_fieldless_variants_only(void) {
    FtResult results[] = { FT_ERROR_TEST_CUSTOM_MESSAGE, FT_ERROR_TEST_INVALID_INPUT };
    for (size_t i = 0; i < sizeof(results) / sizeof(results[0]); i++) {
        size_t before = ft_test_error_drop_count();
        FtError err = ft_error_new(results[i]);
        assert(err != NULL);
        assert(ft_error_result(err) == results[i]);
        struct push_str_buf buf;
        error_message_to_buf(err, &buf);
        assert(buf.len > 0);
        assert(ft_test_error_drop_count() == before);
        ft_error_destroy(err);
        assert(ft_test_error_drop_count() == before + 1);
    }
    assert(ft_error_new(FT_RESULT_SUCCESS) == NULL);
    assert(ft_error_new(FT_ERROR_TEST_NOT_FOUND) == NULL);
    assert(ft_error_new(FT_ERROR_TEST_NUMERIC_ERROR) == NULL);
    assert(ft_error_new(FT_ERROR_TEST_FATAL) == NULL);
    assert(ft_error_new(FT_ERROR_TEST_MIXED_ERROR) == NULL);
    assert(ft_error_new(FT_ERROR_TEST_OPAQUE_UNIT) == NULL);
    assert(ft_error_new(UINT64_MAX) == NULL);
}

/* A never-returning operation has an error output and no success output. */
static FtResult never_callback_fails(void* self_data, FtError* err_out) {
    (void)self_data;
    *err_out = ft_error_new(FT_ERROR_TEST_CUSTOM_MESSAGE);
    return FT_ERROR_TEST_CUSTOM_MESSAGE;
}

static const FtNeverCallbackVtable g_never_callback_vtable = FT_VTABLE(FtNeverCallbackVtable,
    .run = never_callback_fails,
);

void never_returns_report_errors(void) {
    FtError err = NULL;
    assert(ft_never_run_run(ft_never_run_new(), &err) == FT_ERROR_TEST_NUMERIC_ERROR);
    int32_t number = 0;
    ft_error_payload(err, 0, &number, sizeof(number));
    assert(number == 73);
    ft_error_destroy(err);

    size_t before = ft_test_error_drop_count();
    assert(ft_never_run_run(ft_never_run_new(), NULL) == FT_ERROR_TEST_NUMERIC_ERROR);
    assert(ft_test_error_drop_count() == before + 1);

    void* callback =
        ft_vtable_handle_new(FT_NEVER_CALLBACK_TYPE_TAG, &g_never_callback_vtable, NULL);
    err = NULL;
    assert(ft_run_never_callback(callback, &err) == FT_ERROR_TEST_CUSTOM_MESSAGE);
    ft_error_destroy(err);
}

void error_payload_uses_native_field_indices(void) {
    FtWidget widget = ft_widget_new();
    FtError error = NULL;
    assert(ft_widget_fail_with_mixed(widget, &error) == FT_ERROR_TEST_MIXED_ERROR);
    assert(error != NULL);
    int32_t first = 0;
    uint64_t last = 0;
    ft_error_payload(error, 0, &first, sizeof(first));
    ft_error_payload(error, 2, &last, sizeof(last));
    assert(first == 17);
    assert(last == 900);
    ft_error_destroy(error);
    ft_widget_destroy(widget);
}

#ifndef _WIN32
static void assert_payload_access_aborts(FtError error, size_t index, size_t buf_size) {
    pid_t child = fork();
    assert(child >= 0);
    if (child == 0) {
        struct rlimit limit = { 0, 0 };
        assert(setrlimit(RLIMIT_CORE, &limit) == 0);
        assert(freopen("/dev/null", "w", stderr) != NULL);
        uint64_t output = 0;
        ft_error_payload(error, index, &output, buf_size);
        _exit(0);
    }
    int status;
    assert(waitpid(child, &status, 0) == child);
    assert(WIFSIGNALED(status));
    assert(WTERMSIG(status) == SIGABRT);
}

void error_payload_invalid_access_aborts(void) {
    FtWidget widget = ft_widget_new();
    FtError error = NULL;
    assert(ft_widget_fail_with_mixed(widget, &error) == FT_ERROR_TEST_MIXED_ERROR);
    assert(error != NULL);
    assert_payload_access_aborts(error, 1, sizeof(uint64_t));
    assert_payload_access_aborts(error, 3, sizeof(uint64_t));
    assert_payload_access_aborts(error, SIZE_MAX, sizeof(uint64_t));
    assert_payload_access_aborts(error, 0, 0);
    ft_error_destroy(error);
    ft_widget_destroy(widget);

    FtResult fieldless[] = { FT_ERROR_TEST_CUSTOM_MESSAGE, FT_ERROR_TEST_INVALID_INPUT };
    for (size_t i = 0; i < sizeof(fieldless) / sizeof(fieldless[0]); i++) {
        error = ft_error_new(fieldless[i]);
        assert(error != NULL);
        assert_payload_access_aborts(error, 0, sizeof(uint64_t));
        ft_error_destroy(error);
    }
}

#endif

/* ===================================================================== */
/* Vtable / implementable                                                */
/* ===================================================================== */

static int32_t test_process(void* self_data, int32_t input) {
    (void)self_data;
    return input * 2;
}

static FtStr test_processor_name(void* self_data) {
    (void)self_data;
    FtStr s = { .data = "test_proc", .len = 9 };
    return s;
}

static int g_drop_called = 0;

static void test_drop(void* self_data) {
    (void)self_data;
    g_drop_called = 1;
}

static const FtProcessorVtable g_test_vtable = FT_VTABLE(FtProcessorVtable,
    .drop = test_drop,
    .process = test_process,
    .name = test_processor_name,
);

/* Construct a heap-allocated processor handle through the library. */
static void* make_processor_handle(void* user_data) {
    return ft_vtable_handle_new(FT_PROCESSOR_TYPE_TAG, &g_test_vtable, user_data);
}

void vtable_initializer_macro(void) {
    /* A sparse vtable counts all method slots, not just initialized methods. */
    typedef struct {
        uint16_t _num_slots;
        uint16_t _reserved1;
        uint32_t _reserved2;
        void (*drop)(void*);
        void (*__reserved_0)(void);
        void (*__reserved_1)(void);
        int32_t (*process)(void*, int32_t);
    } SparseVtable;
    static const SparseVtable sparse = FT_VTABLE(SparseVtable,
        .process = test_process,
    );
    static const FtProcessorVtable empty = FT_VTABLE(FtProcessorVtable, );
    static const FtEmptyTraitVtable drop_only = FT_VTABLE(FtEmptyTraitVtable,
        .drop = test_drop,
    );
    static const FtRetiredTraitVtable retired = FT_VTABLE(FtRetiredTraitVtable, );

    _Static_assert(offsetof(FtProcessorVtable, drop) == 8, "vtable header must be 8 bytes");
    _Static_assert(FT_VTABLE_LEN(FtProcessorVtable) == 2, "two virtual method slots, excluding drop");
    _Static_assert(FT_VTABLE_LEN(FtEmptyTraitVtable) == 0, "empty trait has no virtual method slots");
    _Static_assert(sizeof(FtEmptyTraitVtable) == 8 + sizeof(drop_only.drop), "empty trait contains only header and drop");
    _Static_assert(FT_VTABLE_LEN(FtRetiredTraitVtable) == 3, "retired slots and gaps still count");
    assert(g_test_vtable._num_slots == 2);
    assert(g_test_vtable._reserved1 == 0);
    assert(g_test_vtable._reserved2 == 0);
    assert(sparse._num_slots == 3);
    assert(sparse.drop == NULL);
    assert(sparse.__reserved_0 == NULL);
    assert(sparse.__reserved_1 == NULL);
    assert(sparse.process(NULL, 21) == 42);
    assert(empty._num_slots == 2);
    assert(empty.drop == NULL);
    assert(empty.process == NULL);
    assert(empty.name == NULL);
    assert(drop_only._num_slots == 0);
    assert(drop_only.drop == test_drop);
    assert(retired._num_slots == 3);
    assert(retired.__reserved_0 == NULL);
    assert(retired.__reserved_1 == NULL);
    assert(retired.__reserved_2 == NULL);
}

void vtable_constructor(void) {
    void* proc = make_processor_handle(NULL);
    assert(proc != NULL);
    /* Just test construction and destroy */
    ft_processor_destroy(proc);
}

void vtable_dyn_dispatch_process(void) {
    FtPipeline p = ft_pipeline_new();
    void* proc = make_processor_handle(NULL);
    ft_pipeline_run(p, proc, 21);
    assert(ft_pipeline_result_count(p) == 1);
    int32_t last = -1;
    FtResult r = ft_pipeline_last_result(p, &last, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(last == 42);
    ft_pipeline_destroy(p);
}

void vtable_drop_callback(void) {
    g_drop_called = 0;
    void* proc = make_processor_handle(NULL);
    /* run() consumes the processor handle, which should trigger drop */
    FtPipeline p = ft_pipeline_new();
    ft_pipeline_run(p, proc, 1);
    assert(g_drop_called == 1);
    ft_pipeline_destroy(p);
}

/* ===================================================================== */
/* Lifetime-parameterized types                                          */
/* ===================================================================== */

void lifetime_type_borrowing_handle(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 77);
    FtView v = ft_view_create(w);
    assert(v != NULL);
    assert(ft_view_source_count(v) == 77);
    ft_view_destroy(v);
    ft_widget_destroy(w);
}

void lifetime_type_reading_through_borrow(void) {
    FtWidget w = ft_widget_new();
    ft_widget_set_count(w, 123);
    FtView v = ft_view_create(w);
    assert(ft_view_source_count(v) == 123);
    ft_view_destroy(v);
    ft_widget_destroy(w);
}

void lifetime_type_str_methods(void) {
    FtWidget w = ft_widget_new();
    FtView v = ft_view_create(w);
    assert_ft_str_eq(ft_view_label(v), "default");
    ft_view_set_label(v, FT_STR("custom"));
    assert_ft_str_eq(ft_view_label(v), "custom");
    ft_view_destroy(v);
    ft_widget_destroy(w);
}

/* ===================================================================== */
/* Optional fd (Result<Option<BorrowedFd>, E>)                          */
/* ===================================================================== */

#ifndef _WIN32
void method_returning_result_optional_fd_some(void) {
    FtWidget w = ft_widget_new();
    int fd = -1;
    FtResult r = ft_widget_maybe_fd(w, 1, &fd, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(fd == 0); /* stdin */
    ft_widget_destroy(w);
}
#endif

#ifndef _WIN32
void method_returning_result_optional_fd_none(void) {
    FtWidget w = ft_widget_new();
    int fd = 99;
    FtResult r = ft_widget_maybe_fd(w, 0, &fd, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(fd == -1); /* None sentinel */
    ft_widget_destroy(w);
}
#endif

#ifndef _WIN32
void method_returning_result_optional_fd_err(void) {
    FtWidget w = ft_widget_new();
    int fd = 99;
    FtResult r = ft_widget_maybe_fd(w, -1, &fd, NULL);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    ft_widget_destroy(w);
}
#endif

/* ===================================================================== */
/* Annotated borrowed returns and owned Self returns                     */
/* ===================================================================== */

void returns_self_keeps_receiver(void) {
    FtCounter c = ft_counter_new(1);
    void (*add)(FtCounter, int32_t) = ft_counter_add;
    void (*peek)(FtCounter) = ft_counter_peek;
    FtResult (*try_add)(FtCounter, int32_t, FtError*) = ft_counter_try_add;
    FtResult (*try_peek)(FtCounter, FtError*) = ft_counter_try_peek;
    add(c, 2);
    peek(c);
    assert(try_add(c, 3, NULL) == FT_RESULT_SUCCESS);
    assert(try_peek(c, NULL) == FT_RESULT_SUCCESS);
    FtError err = NULL;
    assert(try_add(c, -1, &err) == FT_ERROR_TEST_INVALID_INPUT);
    assert(err != NULL);
    ft_error_destroy(err);
    assert(ft_counter_value(c) == 6);
    ft_counter_destroy(c);

    FtWidget w = ft_widget_new();
    ft_widget_with_count(w, 7);
    assert(ft_widget_get_count(w) == 7);
    ft_widget_destroy(w);
}

void self_from_ref_receiver_is_new_handle(void) {
    FtCounter c = ft_counter_new(5);
    FtCounter copy = ft_counter_duplicate(c);
    assert(copy != NULL && copy != c);
    ft_counter_add(copy, 1);
    assert(ft_counter_value(c) == 5 && ft_counter_value(copy) == 6);

    FtCounter taken = ft_counter_take(c);
    assert(taken != NULL && taken != c);
    assert(ft_counter_value(taken) == 5 && ft_counter_value(c) == 0);

    FtCounter negative = ft_counter_new(-1);
    FtError err = NULL;
    assert(ft_counter_try_duplicate(negative, &err) == NULL);
    assert(err != NULL);
    ft_error_destroy(err);
    FtCounter again = ft_counter_try_duplicate(copy, NULL);
    assert(again != NULL && ft_counter_value(again) == 6);

    ft_counter_destroy(again);
    ft_counter_destroy(negative);
    ft_counter_destroy(taken);
    ft_counter_destroy(copy);
    ft_counter_destroy(c);
}

/* ===================================================================== */
/* Fixed-size array params                                               */
/* ===================================================================== */

void array_param_scalars(void) {
    const uint32_t values[3] = { 1, 2, 39 };
    assert(ft_sum_triple(values) == 42);
    const uint32_t pair[2] = { 3, 4 };
    assert(ft_sum_captured_elements(pair) == 7);
    assert(ft_sum_captured_array(pair) == 7);
}

#ifndef _WIN32
/* A pipe whose read end reports EOF once every copy of the write end is
 * closed: handing the write end to the library and then seeing EOF proves
 * the library took ownership and closed it. */
typedef struct {
    int read_fd;
    int write_fd;
} FdProbe;

static FdProbe fd_probe_new(void) {
    int ends[2];
    int r = pipe(ends);
    assert(r == 0);
    r = fcntl(ends[0], F_SETFL, fcntl(ends[0], F_GETFL) | O_NONBLOCK);
    assert(r == 0);
    (void)r;
    FdProbe probe = { ends[0], ends[1] };
    return probe;
}

/* Reads EOF (0) once closed, fails with EAGAIN while a write end is open. */
static int fd_probe_closed(FdProbe probe) {
    char byte;
    return read(probe.read_fd, &byte, 1) == 0;
}

void array_param_moves_owned_fds(void) {
    FtWidget w = ft_widget_new();
    FdProbe a = fd_probe_new();
    FdProbe b = fd_probe_new();
    const int fds[4] = { a.write_fd, -1, b.write_fd, -1 };
    uint32_t planes = 0;
    FtResult r = ft_widget_count_planes(w, fds, &planes, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(planes == 2);
    assert(fd_probe_closed(a));
    assert(fd_probe_closed(b));
    close(a.read_fd);
    close(b.read_fd);
    ft_widget_destroy(w);
}

void array_param_moves_owned_fds_on_error(void) {
    FtWidget w = ft_widget_new();
    FdProbe a = fd_probe_new();
    /* Plane 0 is missing, so the call fails, yet it still owns plane 1. */
    const int fds[4] = { -1, a.write_fd, -1, -1 };
    uint32_t planes = 99;
    FtResult r = ft_widget_count_planes(w, fds, &planes, NULL);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    assert(planes == 99);
    assert(fd_probe_closed(a));
    close(a.read_fd);
    ft_widget_destroy(w);
}

void array_param_trait_dispatch(void) {
    FtWidget w = ft_widget_new();
    int32_t before = ft_widget_get_count(w);
    FdProbe a = fd_probe_new();
    const int fds[2] = { -1, a.write_fd };
    uint32_t received = 0;
    FtResult r = ft_fd_sink_accept(w, fds, &received, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(received == 1);
    assert(ft_widget_get_count(w) == before + 1);
    assert(fd_probe_closed(a));
    const int none[2] = { -1, -1 };
    r = ft_fd_sink_accept(w, none, &received, NULL);
    assert(r == FT_ERROR_TEST_INVALID_INPUT);
    close(a.read_fd);
    ft_widget_destroy(w);
}

/* A C implementation owns the fds it receives. This one keeps them, so the
 * test can tell the library handed them over without closing them. */
typedef struct {
    int fds[2];
    int count;
} KeptFds;

static FtResult keep_fd_sink_accept(void* self_data, const int fds[2], uint32_t* result,
                                    FtError* err_out) {
    (void)err_out;
    KeptFds* kept = self_data;
    uint32_t received = 0;
    for (int i = 0; i < 2; i++) {
        if (fds[i] >= 0) {
            kept->fds[kept->count++] = fds[i];
            received++;
        }
    }
    *result = received;
    return FT_RESULT_SUCCESS;
}

static const FtFdSinkVtable g_keep_fd_sink_vtable = FT_VTABLE(FtFdSinkVtable,
    .accept = keep_fd_sink_accept,
);

/* Only the receiver closes: the fds survive the call while the C callback
 * holds them, and close when it closes them. */
void array_param_vtable_callback(void) {
    KeptFds kept = { { -1, -1 }, 0 };
    FtFdSink sink = ft_vtable_handle_new(FT_FD_SINK_TYPE_TAG, &g_keep_fd_sink_vtable, &kept);
    FdProbe a = fd_probe_new();
    FdProbe b = fd_probe_new();
    const int fds[2] = { a.write_fd, b.write_fd };
    uint32_t received = 0;
    /* Consumes the sink handle. */
    FtResult r = ft_feed_fd_sink(sink, fds, &received, NULL);
    assert(r == FT_RESULT_SUCCESS);
    assert(received == 2);
    assert(kept.count == 2);
    assert(kept.fds[0] == a.write_fd);
    assert(kept.fds[1] == b.write_fd);
    assert(!fd_probe_closed(a));
    assert(!fd_probe_closed(b));
    close(kept.fds[0]);
    close(kept.fds[1]);
    assert(fd_probe_closed(a));
    assert(fd_probe_closed(b));
    close(a.read_fd);
    close(b.read_fd);
}

static int32_t c_sum_shared(void* self_data, const int32_t values[2]) {
    (void)self_data;
    return values[0] + values[1];
}

static void c_double_mut(void* self_data, int32_t values[2]) {
    (void)self_data;
    values[0] *= 2;
    values[1] *= 2;
}

static int32_t c_first_fd(void* self_data, const int fds[2]) {
    (void)self_data;
    return fds[0];
}

static uint32_t c_count_fds(void* self_data, const int* fds, size_t fds_len) {
    (void)self_data;
    (void)fds;
    return (uint32_t)fds_len;
}

static const FtArraySinkVtable g_array_sink_vtable = FT_VTABLE(FtArraySinkVtable,
    .sum_shared = c_sum_shared,
    .double_mut = c_double_mut,
    .first_fd = c_first_fd,
    .count_fds = c_count_fds,
);

/* The library lowers borrowed arrays and a slice of borrowed fds to C
 * callback slots, and reads back what a mutable array slot wrote. */
void array_params_reach_a_c_callback(void) {
    FtArraySink sink = ft_vtable_handle_new(FT_ARRAY_SINK_TYPE_TAG, &g_array_sink_vtable, NULL);
    assert(ft_drive_array_sink(sink) == 3 + 14 + STDIN_FILENO + 2);
}

static uint32_t c_bundle_by_value(void* self_data, FtBorrowedFdBundle bundle) {
    (void)self_data;
    assert(bundle.fds[0] == STDIN_FILENO);
    return bundle.count;
}

static uint32_t c_bundle_by_ref(void* self_data, const FtBorrowedFdBundle* bundle) {
    (void)self_data;
    return bundle->count;
}

static uint32_t c_bundle_in_slice(void* self_data, const FtBorrowedFdBundle* bundles,
                                  size_t bundles_len) {
    (void)self_data;
    uint32_t total = 0;
    for (size_t i = 0; i < bundles_len; i++) total += bundles[i].count;
    return total;
}

static uint32_t c_bundle_in_array(void* self_data, const FtBorrowedFdBundle bundles[2]) {
    (void)self_data;
    return bundles[0].count + bundles[1].count;
}

static void c_bundle_bump(void* self_data, FtBorrowedFdBundle* bundle) {
    (void)self_data;
    bundle->count += 1;
}

static void c_bundle_bump_array(void* self_data, FtBorrowedFdBundle bundles[2]) {
    (void)self_data;
    bundles[0].count += 1;
    bundles[1].count += 1;
}

static const FtBundleSinkVtable g_bundle_sink_vtable = FT_VTABLE(FtBundleSinkVtable,
    .by_value = c_bundle_by_value,
    .by_ref = c_bundle_by_ref,
    .in_slice = c_bundle_in_slice,
    .in_array = c_bundle_in_array,
    .bump = c_bundle_bump,
    .bump_array = c_bundle_bump_array,
);

/* A value struct borrowing the library's local fd reaches C callback slots by
 * value, by reference, in a slice and in an array, and is written back through
 * mutable ones. */
void lifetime_bearing_value_structs_reach_a_c_callback(void) {
    FtBundleSink sink = ft_vtable_handle_new(FT_BUNDLE_SINK_TYPE_TAG, &g_bundle_sink_vtable, NULL);
    assert(ft_drive_bundle_sink(sink) == 1046633);
}

/* Owned strings this library returned move into it in an array taken by
 * value; the returned string is freed by the library. */
void owned_strings_move_in_an_array(void) {
    FtStr parts[2] = { ft_str_owned(FT_STR("plane")), ft_str_owned(FT_STR("s")) };
    FtStr joined = ft_str_join(parts);
    assert_ft_str_eq(joined, "planes");
    ft_str_free(joined);
}

/* Arrays of a lifetime-bearing value struct, in every access mode. */
void array_params_of_lifetime_bearing_value_structs(void) {
    FtBorrowedFdBundle bundle = ft_borrowed_fd_bundle_make();
    FtBorrowedFdBundle bundles[2] = { bundle, bundle };
    assert(ft_borrowed_fd_bundle_array_total(bundles) == 4);
    assert(ft_borrowed_fd_bundle_array_take(bundles) == 4);
    ft_borrowed_fd_bundle_array_bump(bundles);
    assert(bundles[0].count == 3);
    assert(bundles[1].count == 3);
}

/* Only the receiver closes: the fds survive the call while the library holds
 * them, and close when the library drops them. */
void array_param_library_keeps_owned_fds(void) {
    FtFdKeeper keeper = ft_fd_keeper_new();
    FdProbe a = fd_probe_new();
    FdProbe b = fd_probe_new();
    const int fds[4] = { a.write_fd, -1, b.write_fd, -1 };
    assert(ft_fd_keeper_adopt(keeper, fds) == 2);
    assert(!fd_probe_closed(a));
    assert(!fd_probe_closed(b));
    ft_fd_keeper_destroy(keeper);
    assert(fd_probe_closed(a));
    assert(fd_probe_closed(b));
    close(a.read_fd);
    close(b.read_fd);
}
#endif

/* ===================================================================== */
/* Destroy                                                               */
/* ===================================================================== */

void destroy_handle(void) {
    FtWidget w = ft_widget_new();
    ft_widget_destroy(w);
    /* No crash means success */
}

/* A C ErrorForwarder whose error reporting is picked per test. */
typedef enum {
    REPORT_CODE_ONLY,
    REPORT_PAYLOAD_CODE_ONLY,
    REPORT_MISMATCH,
    REPORT_WRONG_TYPE,
    REPORT_OTHER_TAG_CODE_ONLY,
    REPORT_UNKNOWN_CODE_ONLY,
    REPORT_SUCCESS_WITH_ERROR,
} ErrorReport;
static ErrorReport g_error_report;

static FtResult report_error(FtError* err_out) {
    switch (g_error_report) {
    case REPORT_CODE_ONLY:
        *err_out = NULL;
        return FT_ERROR_TEST_CUSTOM_MESSAGE;
    case REPORT_PAYLOAD_CODE_ONLY:
        *err_out = NULL;
        return FT_ERROR_TEST_NUMERIC_ERROR;
    case REPORT_MISMATCH:
        *err_out = ft_error_new(FT_ERROR_TEST_INVALID_INPUT);
        return FT_ERROR_TEST_CUSTOM_MESSAGE;
    case REPORT_WRONG_TYPE:
        *err_out = (FtError)ft_widget_new();
        return FT_ERROR_TEST_CUSTOM_MESSAGE;
    case REPORT_OTHER_TAG_CODE_ONLY:
        /* A payload-free code, but under another type's tag. */
        *err_out = NULL;
        return ((uint64_t)FT_PROCESSOR_TYPE_TAG << 32) | (FT_ERROR_TEST_CUSTOM_MESSAGE & 0xffffffffu);
    case REPORT_UNKNOWN_CODE_ONLY:
        *err_out = NULL;
        return (FT_ERROR_TEST_CUSTOM_MESSAGE & ~(uint64_t)0xffffffffu) | 999u;
    case REPORT_SUCCESS_WITH_ERROR:
        *err_out = ft_error_new(FT_ERROR_TEST_CUSTOM_MESSAGE);
        return FT_RESULT_SUCCESS;
    }
    abort();
}

static FtResult report_value(void* self_data, int32_t* result, FtError* err_out) {
    (void)self_data;
    (void)result;
    return report_error(err_out);
}

static FtGadget report_handle(void* self_data, FtError* err_out) {
    (void)self_data;
    *err_out = NULL; /* A null handle with no error: nothing to report. */
    return NULL;
}

static FtResult report_unit(void* self_data, FtError* err_out) {
    (void)self_data;
    return report_error(err_out);
}

static const FtErrorForwarderVtable g_error_reporter = FT_VTABLE(FtErrorForwarderVtable,
    .forward_value = report_value,
    .forward_handle = report_handle,
    .forward_unit = report_unit,
);

static FtResult roundtrip_reported_error(uint32_t method) {
    void* callback = ft_vtable_handle_new(FT_ERROR_FORWARDER_TYPE_TAG, &g_error_reporter, NULL);
    FtError err = NULL;
    FtResult result = ft_roundtrip_callback_error(callback, method, &err);
    ft_error_destroy(err);
    return result;
}

/* A payload-free error may come back as its code alone. */
void callback_error_code_without_handle(void) {
    g_error_report = REPORT_CODE_ONLY;
    assert(roundtrip_reported_error(0) == FT_ERROR_TEST_CUSTOM_MESSAGE);
    assert(roundtrip_reported_error(2) == FT_ERROR_TEST_CUSTOM_MESSAGE);
}

/* ===================================================================== */
/* Associated types                                                      */
/* ===================================================================== */

/* A C screen; the library owns it and calls drop when done. */
typedef struct {
    int32_t scale;
    int* drops;
} CScreen;

static int32_t c_screen_draw(void* self_data, int32_t value) {
    return value * ((CScreen*)self_data)->scale;
}

static void c_screen_drop(void* self_data) {
    CScreen* screen = self_data;
    (*screen->drops)++;
    free(screen);
}

static const FtScreenVtable g_c_screen_vtable = FT_VTABLE(FtScreenVtable,
    .drop = c_screen_drop,
    .draw = c_screen_draw,
);

/* A C factory: screen `index` scales by 10 + index, the primary by 1. */
typedef struct {
    uint32_t count;
    int screen_drops;
    int dropped;
    int return_panel; /* return a library Panel: breaks the slot contract */
} CScreenFactory;

static FtScreen c_make_screen(CScreenFactory* factory, int32_t scale) {
    if (factory->return_panel) {
        return (FtScreen)ft_panel_new(scale);
    }
    CScreen* screen = malloc(sizeof *screen);
    assert(screen != NULL);
    screen->scale = scale;
    screen->drops = &factory->screen_drops;
    return ft_vtable_handle_new(FT_SCREEN_TYPE_TAG, &g_c_screen_vtable, screen);
}

static uint32_t c_factory_screen_count(void* self_data) {
    return ((CScreenFactory*)self_data)->count;
}

static FtScreen c_factory_create(void* self_data, uint32_t index, FtError* err_out) {
    CScreenFactory* factory = self_data;
    if (index >= factory->count) {
        *err_out = ft_error_new(FT_ERROR_TEST_INVALID_INPUT);
        return NULL;
    }
    return c_make_screen(factory, 10 + (int32_t)index);
}

static FtScreen c_factory_primary(void* self_data) {
    return c_make_screen(self_data, 1);
}

static void c_factory_drop(void* self_data) {
    ((CScreenFactory*)self_data)->dropped = 1;
}

static const FtScreenFactoryVtable g_c_screen_factory_vtable = FT_VTABLE(FtScreenFactoryVtable,
    .drop = c_factory_drop,
    .screen_count = c_factory_screen_count,
    .create = c_factory_create,
    .primary = c_factory_primary,
);

static FtScreenFactory c_screen_factory(CScreenFactory* data) {
    return ft_vtable_handle_new(FT_SCREEN_FACTORY_TYPE_TAG, &g_c_screen_factory_vtable, data);
}

/* The library takes and drops the C screens a C factory returns. */
void associated_type_c_factory(void) {
    CScreenFactory data = { .count = 2 };
    FtCompositor compositor = ft_compositor_new();
    int32_t total = 0;
    FtError err = NULL;
    assert(ft_compositor_render(compositor, c_screen_factory(&data), 5, &total, &err)
           == FT_RESULT_SUCCESS);
    /* primary 5 * 1, then screens 5 * 10 and 5 * 11 */
    assert(total == 110);
    assert(data.screen_drops == 3);
    assert(data.dropped);
    ft_compositor_destroy(compositor);
}

void associated_type_c_factory_error(void) {
    CScreenFactory data = { .count = 1 };
    FtCompositor compositor = ft_compositor_new();
    int32_t total = 0;
    FtError err = NULL;
    assert(ft_compositor_create_past_end(compositor, c_screen_factory(&data), &total, &err)
           == FT_ERROR_TEST_INVALID_INPUT);
    ft_error_destroy(err);
    assert(data.screen_drops == 0);
    assert(data.dropped);
    ft_compositor_destroy(compositor);
}

/* A library factory, through concrete dispatch and called directly. */
void associated_type_library_factory(void) {
    FtCompositor compositor = ft_compositor_new();
    int32_t total = 0;
    FtError err = NULL;
    assert(ft_compositor_render(compositor, ft_board_new(2, 3), 5, &total, &err)
           == FT_RESULT_SUCCESS);
    /* primary 5 * 3, then screens 5 * 3 and 5 * 4 */
    assert(total == 50);
    ft_compositor_destroy(compositor);

    FtBoard board = ft_board_new(2, 3);
    FtPanel panel = ft_board_create(board, 1, &err);
    assert(panel != NULL && err == NULL);
    assert(ft_screen_draw(panel, 5) == 20);
    ft_panel_destroy(panel);
    assert(ft_board_create(board, 2, &err) == NULL);
    assert(ft_error_result(err) == FT_ERROR_TEST_INVALID_INPUT);
    ft_error_destroy(err);
    ft_board_destroy(board);
}

/* Contract violations that must abort rather than return. */
static void abort_case(const char* name) {
    if (strcmp(name, "payload-code-only") == 0) {
        g_error_report = REPORT_PAYLOAD_CODE_ONLY;
        roundtrip_reported_error(2);
    } else if (strcmp(name, "code-mismatch") == 0) {
        g_error_report = REPORT_MISMATCH;
        roundtrip_reported_error(2);
    } else if (strcmp(name, "wrong-error-type") == 0) {
        g_error_report = REPORT_WRONG_TYPE;
        roundtrip_reported_error(2);
    } else if (strcmp(name, "other-tag-code-only") == 0) {
        g_error_report = REPORT_OTHER_TAG_CODE_ONLY;
        roundtrip_reported_error(2);
    } else if (strcmp(name, "unknown-code-only") == 0) {
        g_error_report = REPORT_UNKNOWN_CODE_ONLY;
        roundtrip_reported_error(2);
    } else if (strcmp(name, "success-with-error") == 0) {
        /* Call the slot directly: without the check, success would return. */
        g_error_report = REPORT_SUCCESS_WITH_ERROR;
        void* callback = ft_vtable_handle_new(FT_ERROR_FORWARDER_TYPE_TAG, &g_error_reporter, NULL);
        FtError err = NULL;
        ft_error_forwarder_forward_unit(callback, &err);
        ft_error_forwarder_destroy(callback);
    } else if (strcmp(name, "null-handle-without-error") == 0) {
        roundtrip_reported_error(1);
    } else if (strcmp(name, "error-result-wrong-type") == 0) {
        ft_error_result((FtError)ft_widget_new());
    } else if (strcmp(name, "consume-wrong-type") == 0) {
        ft_gadget_value((FtGadget)ft_widget_new());
    } else if (strcmp(name, "borrow-wrong-type") == 0) {
        FtWidget widget = ft_widget_new();
        ft_widget_read_gadget(widget, (FtGadget)widget);
    } else if (strcmp(name, "borrow-mut-wrong-type") == 0) {
        FtWidget widget = ft_widget_new();
        ft_widget_update_gadget(widget, (FtGadget)widget, 1);
    } else if (strcmp(name, "trait-impl-wrong-receiver") == 0) {
        ft_apple_value((FtApple)ft_widget_new());
    } else if (strcmp(name, "null-receiver") == 0) {
        ft_widget_get_count(NULL);
    } else if (strcmp(name, "null-borrow") == 0) {
        ft_widget_read_gadget(ft_widget_new(), NULL);
    } else if (strcmp(name, "associated-library-handle") == 0) {
        /* Only a vtable object of the bound trait may be returned. */
        CScreenFactory data = { .count = 0, .return_panel = 1 };
        int32_t total = 0;
        FtError err = NULL;
        ft_compositor_render(ft_compositor_new(), c_screen_factory(&data), 1, &total, &err);
    } else if (strcmp(name, "foreign-mut-replaced") == 0) {
        /* The callee replaces the wrapper, which frees `item`. */
        FlForeignItem item = ft_create_foreign_item(FT_STR("original"), 10);
        ft_replace_foreign_item(item, 42);
    } else {
        assert(!"unknown abort case");
    }
}

static const char* const g_abort_cases[] = {
    "consume-wrong-type", "payload-code-only", "code-mismatch", "wrong-error-type",
    "other-tag-code-only", "unknown-code-only", "null-handle-without-error",
    "success-with-error", "borrow-wrong-type", "borrow-mut-wrong-type",
    "trait-impl-wrong-receiver", "null-receiver", "null-borrow", "error-result-wrong-type",
    "foreign-mut-replaced", "associated-library-handle",
};

#ifndef _WIN32
void contract_violations_abort(void) {
    for (size_t i = 0; i < sizeof(g_abort_cases) / sizeof(g_abort_cases[0]); i++) {
        pid_t child = fork();
        assert(child >= 0);
        if (child == 0) {
            struct rlimit limit = { 0, 0 };
            assert(setrlimit(RLIMIT_CORE, &limit) == 0);
            assert(freopen("/dev/null", "w", stderr) != NULL);
            abort_case(g_abort_cases[i]);
            _exit(0);
        }
        int status;
        assert(waitpid(child, &status, 0) == child);
        assert(WIFSIGNALED(status));
        assert(WTERMSIG(status) == SIGABRT);
    }
}
#endif

/* Owned strings and paths: returned by the library, then either freed through
 * it or passed back to it, which consumes them. */
void owned_strings_and_paths(void) {
    FtStr text = ft_str_owned(FT_STR("plane"));
    FtStr longer = ft_str_append(text, FT_STR("s")); /* consumes text */
    assert(longer.len == 6);
    assert(memcmp(longer.data, "planes", 6) == 0);
    ft_str_free(longer);

    FtPath path = ft_path_owned(FT_STR("/dev/dri/card0"));
    assert(path.len == strlen("/dev/dri/card0"));
    assert(memcmp(path.data, "/dev/dri/card0", path.len) == 0);
    ft_path_free(path);
    assert(ft_path_owned_len(ft_path_owned(FT_STR("/tmp"))) == 4); /* consumed */

    FtStr none = { NULL, 0 };
    ft_str_free(none); /* NULL is a no-op */
}

/* FT_STR(NULL) is {NULL, 0}: a required string parameter reads it as empty. */
void null_string_is_empty(void) {
    FtWidget w = ft_widget_with_name(FT_STR(NULL));
    assert(ft_widget_name(w).len == 0);
    ft_widget_destroy(w);
}

void destroy_null_handle(void) {
    /* destroy(NULL) should be safe */
    ft_widget_destroy(NULL);
}

/* ===================================================================== */
/* Main                                                                  */
/* ===================================================================== */

int main(int argc, char** argv) {
#ifdef _WIN32
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
#endif
    if (argc == 5 && strcmp(argv[1], "--payload-abort-case") == 0) {
        FtError error = NULL;
        FtWidget widget = NULL;
        if (strcmp(argv[2], "mixed") == 0) {
            widget = ft_widget_new();
            assert(ft_widget_fail_with_mixed(widget, &error) == FT_ERROR_TEST_MIXED_ERROR);
        } else {
            assert(strcmp(argv[2], "unit") == 0 || strcmp(argv[2], "empty") == 0);
            error = ft_error_new(strcmp(argv[2], "unit") == 0 ? FT_ERROR_TEST_CUSTOM_MESSAGE : FT_ERROR_TEST_INVALID_INPUT);
        }
        assert(error != NULL);
        uint64_t output = 0;
        ft_error_payload(error, (size_t)strtoull(argv[3], NULL, 10), &output, (size_t)strtoull(argv[4], NULL, 10));
        ft_error_destroy(error);
        if (widget != NULL) ft_widget_destroy(widget);
        return 0; /* The parent requires an abort, so returning is a failure. */
    }
    if (argc == 3 && strcmp(argv[1], "--abort-case") == 0) {
        abort_case(argv[2]);
        return 0; /* The parent requires an abort, so returning is a failure. */
    }
#ifndef _WIN32
    if (argc == 2 && strcmp(argv[1], "--payload-abort-tests") == 0) {
        RUN_TEST(error_payload_invalid_access_aborts);
        RUN_TEST(contract_violations_abort);
        return 0;
    }
#endif
    assert(argc == 1);
    printf("Running ffier C integration tests...\n");

    printf("\n[constructors]\n");
    RUN_TEST(static_method_returning_self);
    RUN_TEST(static_method_returning_self_with_str_param);

    printf("\n[receivers]\n");
    RUN_TEST(immutable_ref_method_returning_primitive);
    RUN_TEST(mutable_ref_method_void_return);
    RUN_TEST(by_value_method_void_return);
    RUN_TEST(returns_self_keeps_receiver);
    RUN_TEST(self_from_ref_receiver_is_new_handle);

    printf("\n[primitive types]\n");
    RUN_TEST(method_returning_bool);
    RUN_TEST(method_with_i64_param_returning_i64);

    printf("\n[string/bytes]\n");
    RUN_TEST(method_returning_str);
    RUN_TEST(null_string_is_empty);
    RUN_TEST(owned_strings_and_paths);
    RUN_TEST(method_returning_bytes);
    RUN_TEST(method_with_str_param_returning_str);

    printf("\n[str slice param]\n");
    RUN_TEST(method_with_str_slice_param);
    RUN_TEST(method_with_bytes_param);
    RUN_TEST(method_with_mutable_bytes_param);
    RUN_TEST(method_with_path_param);
    RUN_TEST(method_with_optional_path_param);

    printf("\n[file descriptors]\n");
    #ifndef _WIN32
    RUN_TEST(method_with_borrowed_fd_param);
    #endif
    #ifndef _WIN32
    RUN_TEST(method_with_borrowed_fd_returning_owned_fd);
    #endif

    printf("\n[result returns]\n");
    RUN_TEST(never_returns_report_errors);
    RUN_TEST(callback_error_code_without_handle);
    RUN_TEST(method_returning_result_void_ok);
    RUN_TEST(method_returning_result_void_err);
    RUN_TEST(method_returning_result_value_ok);
    RUN_TEST(method_returning_result_value_err);
    RUN_TEST(method_returning_result_str_ok);
    RUN_TEST(method_returning_result_str_err);
    RUN_TEST(method_returning_result_handle_ok);
    RUN_TEST(method_returning_result_handle_err);
    RUN_TEST(method_returning_result_fail_with_value);

    printf("\n[handle params]\n");
    RUN_TEST(method_with_borrowed_handle_param);
    RUN_TEST(method_with_mutable_handle_param);
    RUN_TEST(method_returning_handle);

    printf("\n[macro-generated exports]\n");
    RUN_TEST(macro_generated_export_takes_handle_by_value);
    RUN_TEST(macro_generated_export_takes_handle_by_reference);

    printf("\n[builder pattern]\n");
    RUN_TEST(builder_method_returning_self);
    RUN_TEST(builder_method_returning_result_self_ok);
    RUN_TEST(builder_method_returning_result_self_err);
    RUN_TEST(builder_consuming_self_returning_other_handle);
    RUN_TEST(builder_consuming_self_returning_result_handle_ok);
    RUN_TEST(builder_consuming_self_returning_result_handle_err);

    printf("\n[error type]\n");
    RUN_TEST(error_result_constants);
    RUN_TEST(error_name_custom_message);
    RUN_TEST(error_name_not_found);
    RUN_TEST(error_name_success);
    RUN_TEST(error_handle_message_and_destroy);
    RUN_TEST(error_handle_null_safe);
    RUN_TEST(error_factory_constructs_fieldless_variants_only);
    RUN_TEST(error_payload_uses_native_field_indices);

    printf("\n[vtable/implementable]\n");
    RUN_TEST(vtable_initializer_macro);
    RUN_TEST(vtable_dyn_dispatch_process);

    RUN_TEST(vtable_drop_callback);

    printf("\n[lifetime types]\n");
    RUN_TEST(lifetime_type_borrowing_handle);
    RUN_TEST(lifetime_type_reading_through_borrow);
    RUN_TEST(lifetime_type_str_methods);

    printf("\n[optional fd]\n");
    #ifndef _WIN32
    RUN_TEST(method_returning_result_optional_fd_some);
    #endif
    #ifndef _WIN32
    RUN_TEST(method_returning_result_optional_fd_none);
    #endif
    #ifndef _WIN32
    RUN_TEST(method_returning_result_optional_fd_err);
    #endif

    printf("\n[array params]\n");
    RUN_TEST(array_param_scalars);
    #ifndef _WIN32
    RUN_TEST(array_param_moves_owned_fds);
    RUN_TEST(array_param_moves_owned_fds_on_error);
    RUN_TEST(array_param_trait_dispatch);
    RUN_TEST(array_param_vtable_callback);
    RUN_TEST(array_param_library_keeps_owned_fds);
    RUN_TEST(array_params_reach_a_c_callback);
    RUN_TEST(lifetime_bearing_value_structs_reach_a_c_callback);
    RUN_TEST(owned_strings_move_in_an_array);
    RUN_TEST(array_params_of_lifetime_bearing_value_structs);
    #endif

    printf("\n[value structs]\n");
    RUN_TEST(value_struct_inline_and_by_pointer);
    RUN_TEST(value_struct_array_fields);
    RUN_TEST(fixed_array_parameter);
    RUN_TEST(value_struct_slice);
    RUN_TEST(exported_constants);
    RUN_TEST(value_slice_of_enums_and_bitflags);
    RUN_TEST(value_slice_reaches_a_c_callback);
    #ifndef _WIN32
    RUN_TEST(value_struct_lifetime_array_of_fds);
    #endif
    RUN_TEST(value_struct_inline_field_of_struct);
    RUN_TEST(value_struct_result_return);
    RUN_TEST(value_struct_optional_return);
    RUN_TEST(value_struct_optional_return_free_function);
    RUN_TEST(value_struct_plain_option_return);
    RUN_TEST(value_struct_optional_pointer_params);
    RUN_TEST(null_err_out_is_a_valid_caller_choice);
    RUN_TEST(value_struct_result_return_only);

    printf("\n[associated types]\n");
    RUN_TEST(associated_type_c_factory);
    RUN_TEST(associated_type_c_factory_error);
    RUN_TEST(associated_type_library_factory);

    printf("\n[destroy]\n");
    RUN_TEST(destroy_handle);
    RUN_TEST(destroy_null_handle);

    printf("\nAll %d tests passed!\n", test_count);
    return 0;
}
