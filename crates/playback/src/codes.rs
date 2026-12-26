//! The error codes of playback (see `moss_platform::api::codes`).

moss_platform::error_codes! {
    // 400
    INVALID_AUDIO = "invalid_audio", BAD_REQUEST, "The audio track is invalid.";
    INVALID_CLIENT_NAME = "invalid_client_name", BAD_REQUEST, "The client name is too long.";
    INVALID_CLIENT_VERSION = "invalid_client_version", BAD_REQUEST, "The client version is too long.";
    INVALID_PREFERENCES = "invalid_preferences", BAD_REQUEST, "The preferences document is invalid.";
    INVALID_PROFILE = "invalid_profile", BAD_REQUEST, "The quality profile is invalid.";
    INVALID_PLAYER_ID = "invalid_player_id", BAD_REQUEST, "The player id is too long.";
    INVALID_PLAYER_REPORT = "invalid_player_report", BAD_REQUEST, "The player report is invalid.";
    INVALID_QUALITY = "invalid_quality", BAD_REQUEST, "The quality definition is invalid.";
    INVALID_SAVE = "invalid_save", BAD_REQUEST, "A field of the save request is invalid; `details.field` names it.";
    INVALID_SUBTITLE = "invalid_subtitle", BAD_REQUEST, "The subtitle track is invalid.";
    // 403
    FORBIDDEN_ORIGIN = "forbidden_origin", FORBIDDEN, "A page of another site sent the request: a WebSocket, or a POST, PUT, PATCH or DELETE under /api/ without a bearer token.";
    REMOVED = "removed", FORBIDDEN, "The host removed the caller from this Watch Party room. Only an invite of the host lets them in again.";
    // 404
    FILE_NOT_FOUND = "file_not_found", NOT_FOUND, "The file does not belong to the item.";
    SESSION_NOT_FOUND = "session_not_found", NOT_FOUND, "The playback session does not exist, or belongs to another user.";
    NO_PROGRESS = "no_progress", NOT_FOUND | NORMAL, "No progress is stored for the item.";
    NOT_IN_ROOM = "not_in_room", NOT_FOUND | NORMAL, "The caller is in no Watch Party room.";
    // 409
    NO_PLAYABLE_FILE = "no_playable_file", CONFLICT, "The item has no file to play.";
    USER_IN_ROOM = "user_in_room", CONFLICT, "The user is already in a Watch Party room.";
    // 422
    BAD_NAME = "bad_name", UNPROCESSABLE_ENTITY, "The Watch Party room name is invalid.";
    CANNOT_PLAY = "cannot_play", UNPROCESSABLE_ENTITY, "No playback plan fits the file and client.";
    INVALID_STREAM_LAYOUT = "invalid_stream_layout", UNPROCESSABLE_ENTITY, "The on-demand file's post list is invalid or cannot be read.";
    NO_FILE = "no_file", UNPROCESSABLE_ENTITY, "The item has no playable file for a Watch Party room.";
    PROBE_FAILED = "probe_failed", UNPROCESSABLE_ENTITY, "The file could not be probed.";
    // 503
    PREPARING = "preparing", SERVICE_UNAVAILABLE, "The file is being prepared for its first play, or the server has just started and still tests its ffmpeg; retry after Retry-After.";
    SOURCE_UNAVAILABLE = "source_unavailable", SERVICE_UNAVAILABLE, "The file streams from a download source that is not available now; `details.reason` says why.";
    TRANSCODE_BUSY = "transcode_busy", SERVICE_UNAVAILABLE, "The server converts as many videos as it may. Retry after Retry-After.";
}
