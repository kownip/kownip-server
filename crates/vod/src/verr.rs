//! Sentinel errors shared by the internal request pipeline and the public API
//! (stage 6 Part C).
//!
//! The root package aliases these values, so a caller can write
//! `err.is(&ERR_UNSUPPORTED_CODEC)` over an error produced deep inside
//! `httpx` without either side importing the other.

sentinel!(
    /// Reports a container the demuxers cannot identify.
    pub ERR_UNSUPPORTED_FORMAT, "video: unsupported container format"
);
sentinel!(
    /// Reports a codec the target cannot carry.
    pub ERR_UNSUPPORTED_CODEC, "video: unsupported codec for target"
);
sentinel!(
    /// Makes the Authorizer answer 401.
    pub ERR_UNAUTHORIZED, "video: unauthorized"
);
sentinel!(
    /// Makes the Authorizer answer 403.
    pub ERR_FORBIDDEN, "video: forbidden"
);
