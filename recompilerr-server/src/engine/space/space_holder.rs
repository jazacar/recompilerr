use std::fmt;

/// Who uses some space, for the administrator who wants to know what a build waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpaceHolder {
    Build { title: String },
    Upload { file_name: String },
    Import { file_name: String },
    Export { file_name: String },
    /// A finished file that waits for its upload to the cloud
    Package { file_name: String },
}

impl fmt::Display for SpaceHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build { title } => write!(f, "the build of {}", title),
            Self::Upload { file_name } => write!(f, "the upload of {}", file_name),
            Self::Import { file_name } => write!(f, "the import of {}", file_name),
            Self::Export { file_name } => write!(f, "the export of {}", file_name),
            Self::Package { file_name } => {
                write!(f, "the package {}, which waits for its upload", file_name)
            }
        }
    }
}
