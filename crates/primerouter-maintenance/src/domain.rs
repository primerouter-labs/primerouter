#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    User,
    Partner,
}

impl Product {
    pub fn name(self) -> &'static str {
        match self {
            Self::User => "PrimeRouter",
            Self::Partner => "PrimeRouter Partner",
        }
    }
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::User => "RESET-USER-CLIENT",
            Self::Partner => "RESET-PARTNER-CLIENT",
        }
    }
    pub fn identifier(self) -> &'static str {
        match (self, cfg!(debug_assertions)) {
            (Self::User, false) => "com.primerouter.user-client",
            (Self::User, true) => "com.primerouter.user-client.debug",
            (Self::Partner, false) => "com.primerouter.partner",
            (Self::Partner, true) => "com.primerouter.partner.debug",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalResetErrorCode {
    Busy,
    ConfirmationRequired,
    AlreadyScheduled,
    ProgramParentMissing,
    ConfirmationMismatch,
    ActiveInstance,
    RestartFailed,
    UnsafePath,
    PlatformPathUnavailable,
    DirectoryBusy,
    FileBusy,
    WorkingDirectory,
    OpenDirectoryOrProgram,
    OpenFiles,
    OpenFileInspectionFailed,
    ParentMismatch,
    ParentStillRunning,
    ParentUnknown,
}

impl LocalResetErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "LOCAL_RESET_BUSY",
            Self::ConfirmationRequired => "LOCAL_RESET_CONFIRMATION_REQUIRED",
            Self::AlreadyScheduled => "LOCAL_RESET_ALREADY_SCHEDULED",
            Self::ProgramParentMissing => "LOCAL_RESET_PROGRAM_PARENT_MISSING",
            Self::ConfirmationMismatch => "LOCAL_RESET_CONFIRMATION_MISMATCH",
            Self::ActiveInstance => "LOCAL_RESET_ACTIVE_INSTANCE",
            Self::RestartFailed => "LOCAL_RESET_RESTART_FAILED",
            Self::UnsafePath => "LOCAL_RESET_UNSAFE_PATH",
            Self::PlatformPathUnavailable => "LOCAL_RESET_PLATFORM_PATH_UNAVAILABLE",
            Self::DirectoryBusy => "LOCAL_RESET_DIRECTORY_BUSY",
            Self::FileBusy => "LOCAL_RESET_FILE_BUSY",
            Self::WorkingDirectory => "LOCAL_RESET_WORKING_DIRECTORY",
            Self::OpenDirectoryOrProgram => "LOCAL_RESET_OPEN_DIRECTORY_OR_PROGRAM",
            Self::OpenFiles => "LOCAL_RESET_OPEN_FILES",
            Self::OpenFileInspectionFailed => "LOCAL_RESET_OPEN_FILE_INSPECTION_FAILED",
            Self::ParentMismatch => "LOCAL_RESET_PARENT_MISMATCH",
            Self::ParentStillRunning => "LOCAL_RESET_PARENT_STILL_RUNNING",
            Self::ParentUnknown => "LOCAL_RESET_PARENT_UNKNOWN",
        }
    }
}

impl std::fmt::Display for LocalResetErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
