//! The error the frames crate's public functions return.

use psf_guard_api::error::AppError;

/// Why a frames function failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The catalog's database refused a query.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// The catalog has no target with this id.
    #[error("target {0} not found")]
    TargetNotFound(psf_stacking::ids::TargetId),
    /// A stop request ended the work before it changed anything.
    #[error("Stopped")]
    Stopped,
    /// The rejects or their files changed since the removal preview.
    #[error("The rejects changed since the preview; preview again.")]
    StaleRemovalPlan,
    /// A stored upload path runs through a symbolic link or junction, so
    /// PSF Guard does not follow it.
    #[error("mapped image path contains a symbolic link or junction")]
    LinkedPath,
    /// Any other failure, in words.
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<Error> for AppError {
    fn from(error: Error) -> Self {
        match error {
            Error::Database(error) => AppError::db(error),
            Error::TargetNotFound(_) => AppError::NotFound,
            Error::Stopped | Error::StaleRemovalPlan | Error::LinkedPath => {
                AppError::Conflict(error.to_string())
            }
            Error::Other(error) => AppError::InternalError(format!("{error:#}")),
        }
    }
}

impl Error {
    /// The error a catalog step ended with: the frames error it carried,
    /// or any other failure.
    pub fn from_step(error: anyhow::Error) -> Self {
        error.downcast::<Self>().unwrap_or_else(Self::Other)
    }
}

impl From<psf_guard_core::catalog::StoreFailure> for Error {
    fn from(failure: psf_guard_core::catalog::StoreFailure) -> Self {
        Self::Other(failure.into())
    }
}

impl psf_guard_core::catalog::StoreError for Error {
    fn is_corruption(&self) -> bool {
        match self {
            Self::Database(error) => psf_guard_core::catalog::is_corruption_error(error),
            Self::Other(error) => psf_guard_core::catalog::error_is_corruption(error),
            Self::TargetNotFound(_) | Self::Stopped | Self::StaleRemovalPlan | Self::LinkedPath => {
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_target_answers_not_found_and_a_query_failure_a_database_error() {
        assert!(matches!(
            AppError::from(Error::TargetNotFound(psf_stacking::ids::TargetId(7))),
            AppError::NotFound
        ));
        let failure = rusqlite::Error::InvalidQuery;
        assert!(matches!(
            AppError::from(Error::from(failure)),
            AppError::DatabaseError(_)
        ));
        assert!(matches!(
            AppError::from(Error::StaleRemovalPlan),
            AppError::Conflict(message) if message.contains("preview again")
        ));
    }
}
