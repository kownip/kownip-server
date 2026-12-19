//! The admin portal's API. Port of `internal/admin`.
#![deny(unsafe_code)]

#[cfg(test)]
mod admin_tests;

pub mod accessadmin;
pub mod acquisition;
pub mod adminsearch;
#[cfg(feature = "bug-reports")]
pub mod bug_reports;
pub mod codes;
pub mod dashboard;
pub mod diagnostics;
pub mod hardware;
pub mod images;
pub mod insights;
pub mod issues;
pub mod jobsapi;
pub mod metricshistory;
pub mod naming;
pub mod quality;
pub mod schedules;
pub mod services;
pub mod settings;
pub mod streams;
pub mod titles;
pub mod useradmin;
