use std::{error, ffi::NulError, fmt};

/// Error returned by the safe OpenConnect wrapper.
#[derive(Debug)]
pub enum Error {
    /// A Rust string contained an interior NUL byte and cannot cross the C ABI.
    Nul(NulError),
    /// OpenConnect returned a non-zero status code.
    Native { operation: &'static str, code: i32 },
    /// A native API unexpectedly returned a null pointer or missing value.
    Missing(&'static str),
    /// A value violates a native API precondition.
    Invalid(&'static str),
    /// A platform I/O operation failed.
    Io(std::io::Error),
}

impl Error {
    pub(crate) const fn native(operation: &'static str, code: i32) -> Self {
        Self::Native { operation, code }
    }

    pub(crate) const fn missing(value: &'static str) -> Self {
        Self::Missing(value)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nul(error) => write!(formatter, "string cannot cross the C ABI: {error}"),
            Self::Native { operation, code } => {
                write!(
                    formatter,
                    "OpenConnect failed to {operation} (status {code})"
                )
            }
            Self::Missing(value) => write!(formatter, "OpenConnect did not return {value}"),
            Self::Invalid(value) => write!(formatter, "invalid OpenConnect value: {value}"),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Nul(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Native { .. } | Self::Missing(_) | Self::Invalid(_) => None,
        }
    }
}

impl From<NulError> for Error {
    fn from(error: NulError) -> Self {
        Self::Nul(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn check_zero(code: i32, operation: &'static str) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::native(operation, code))
    }
}

pub(crate) unsafe fn string_from_ptr(pointer: *const std::ffi::c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the caller establishes that `pointer` is a live C string.
    Some(
        unsafe { std::ffi::CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned(),
    )
}
