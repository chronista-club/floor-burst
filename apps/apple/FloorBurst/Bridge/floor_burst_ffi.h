#ifndef FLOOR_BURST_FFI_H
#define FLOOR_BURST_FFI_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FbAudioReader FbAudioReader;
typedef struct FbSession FbSession;

char *fb_avatar_mesh_json(void);
char *fb_preview_club_frame_json(const char *resources_dir_utf8, uint32_t preset_mode);
char *fb_normalize_field_key(const char *raw_utf8, char **error_out);
void fb_string_free(char *ptr);

FbSession *fb_session_start_demo(const char *resources_dir_utf8, bool follow_self);
void fb_session_set_demo_club_preset(FbSession *session, uint32_t preset_mode);

FbSession *fb_session_connect_live(
    const char *server_addr_utf8,
    const char *display_name_utf8,
    const char *resources_dir_utf8,
    const char *custom_club_path_utf8,
    uint64_t latency_ms,
    char **error_out
);

FbSession *fb_session_connect_live_auth(
    const char *server_addr_utf8,
    const char *field_utf8,
    const char *join_token_utf8,
    const char *display_name_utf8,
    const char *resources_dir_utf8,
    const char *custom_club_path_utf8,
    uint64_t latency_ms,
    char **error_out
);

FbAudioReader *fb_session_take_audio_reader(FbSession *session);
void fb_session_restore_audio_reader(FbSession *session, FbAudioReader *reader);

uint32_t fb_audio_reader_render_planar_f32(
    FbAudioReader *reader,
    uint64_t host_ticks,
    int64_t output_latency_us,
    float *out_left,
    float *out_right,
    uint32_t frame_count
);

void fb_audio_reader_free(FbAudioReader *reader);

void fb_session_advance_muted_clock(FbSession *session);
char *fb_session_poll_frame_json(FbSession *session);
void fb_session_send_pose(FbSession *session, float x, float y, float z, float yaw_deg);
void fb_session_free(FbSession *session);

#ifdef __cplusplus
}
#endif

#endif /* FLOOR_BURST_FFI_H */
