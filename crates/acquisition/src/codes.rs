//! The error codes of acquisition (see `moss_platform::api::codes`).

moss_platform::error_codes! {
    // 400
    INVALID_DOWNLOAD_CLIENT = "invalid_download_client", BAD_REQUEST, "The download client settings are invalid.";
    INVALID_INDEXER = "invalid_indexer", BAD_REQUEST, "The indexer settings are invalid.";
    INVALID_PATH_MAPPING = "invalid_path_mapping", BAD_REQUEST, "A path mapping of the download client is invalid; `details.field` names it.";
    INVALID_REQUEST = "invalid_request", BAD_REQUEST, "The request for a title is invalid; `details.field` names the field.";
    INVALID_STATE = "invalid_state", BAD_REQUEST, "The state filter is not one of the allowed values.";
    // 403
    MISSING_PERMISSION = "missing_permission", FORBIDDEN, "The user lacks a permission the request needs; `details.permission` names it.";
    // 409
    FOLDER_TAKEN = "folder_taken", CONFLICT, "The target folder already holds files that are not the title's.";
    REQUEST_EXISTS = "request_exists", CONFLICT, "It is already requested in that library. `details.request_id` names the request when it is the caller's own, or for an administrator.";
    REQUEST_STATE = "request_state", CONFLICT, "The request is not in a state that allows this.";
    // 422
    FIELD_NOT_FOR_MODE = "field_not_for_mode", UNPROCESSABLE_ENTITY, "The field does not belong to the download client's mode; `details.field` names it.";
    MODE_FIXED = "mode_fixed", UNPROCESSABLE_ENTITY, "A built-in download client's kind and mode are set when it is made and cannot change.";
}
