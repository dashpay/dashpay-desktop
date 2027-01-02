//! Files of the user alone on Windows: the access list names the user, the system
//! and the computer's administrators, as that of a profile folder does, and takes
//! nothing from the folder. An administrator can take any file over anyway. Named
//! here, they can also read it from a drive whose Windows is gone, where nobody is
//! the user any more.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::mem::{MaybeUninit, size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{
    BOOL, ERROR_INVALID_OWNER, ERROR_NOT_SUPPORTED, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, CreateWellKnownSid,
    DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation,
    INHERITED_ACE, InitializeAcl, InitializeSecurityDescriptor, OWNER_SECURITY_INFORMATION, PSID,
    SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
    SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner,
    TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, GetVolumeInformationByHandleW,
};
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, FILE_PERSISTENT_ACLS, SECURITY_DESCRIPTOR_REVISION,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn checked(ok: BOOL) -> io::Result<()> {
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn with_user_sid<T>(f: impl FnOnce(PSID) -> io::Result<T>) -> io::Result<T> {
    let mut token = null_mut();
    // SAFETY: The output is writable and the returned token is owned by this call.
    unsafe {
        checked(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?
    };
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    const USER_BYTES: usize = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    let mut user = [0usize; USER_BYTES.div_ceil(size_of::<usize>())];
    let mut written = 0;
    // SAFETY: The aligned buffer is large enough for TOKEN_USER and its SID.
    // The SID points into this buffer, which lives through the callback.
    unsafe {
        checked(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut written,
        ))?;
        f((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

const SID_WORDS: usize = (SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<usize>());

/// The SID of an account that every Windows has.
fn well_known(account: WELL_KNOWN_SID_TYPE) -> io::Result<[usize; SID_WORDS]> {
    let mut sid = [0usize; SID_WORDS];
    let mut len = size_of_val(&sid) as u32;
    // SAFETY: The buffer is aligned, and as large as any SID.
    unsafe {
        checked(CreateWellKnownSid(
            account,
            null_mut(),
            sid.as_mut_ptr().cast(),
            &mut len,
        ))?;
    }
    Ok(sid)
}

/// Calls `f` with those who have access: the user, first, then the system and the
/// administrators. The SIDs live through the call.
fn with_allowed<T>(f: impl FnOnce([PSID; 3]) -> io::Result<T>) -> io::Result<T> {
    let mut system = well_known(WinLocalSystemSid)?;
    let mut administrators = well_known(WinBuiltinAdministratorsSid)?;
    with_user_sid(|user| {
        f([
            user,
            system.as_mut_ptr().cast(),
            administrators.as_mut_ptr().cast(),
        ])
    })
}

/// The new file, its access checked: one that did not take it is deleted.
pub(super) fn create(path: &Path) -> io::Result<File> {
    let at = resolved(path)?;
    match make(&at)? {
        (file, None) => Ok(file),
        (file, Some(error)) => Err(discard(file, &at, error)),
    }
}

/// `path` in its folder as that resolves now: what is made there is deleted there,
/// wherever `path` leads by then.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Not every drive can say what a folder resolves to (some RAM and encrypted disks).
    let parent = std::fs::canonicalize(parent).or_else(|_| std::path::absolute(parent))?;
    Ok(parent.join(name))
}

/// The new file, and why it does not have its access, if it doesn't.
fn make(at: &Path) -> io::Result<(File, Option<io::Error>)> {
    let file = open_new(at)?;
    let error = with_allowed(|sids| verify(&file, sids)).err();
    Ok((file, error))
}

fn discard(file: File, at: &Path, error: io::Error) -> io::Error {
    drop(file);
    let _ = std::fs::remove_file(at);
    error
}

/// [`create`] for what is sealed in itself: a drive that refuses the access, or
/// hands it back changed (FAT, some servers), gets the file all the same, as the
/// drive makes it, and that is logged. Only a file that can't be made is an error.
pub(super) fn create_sealed(path: &Path) -> io::Result<File> {
    let at = resolved(path)?;
    let (file, error) = match make(&at) {
        Ok(made) => made,
        Err(error) => (create_plain(&at)?, Some(error)),
    };
    if let Some(error) = error {
        tracing::warn!(%error, "a sealed file has the access its drive gives it");
    }
    Ok(file)
}

/// [`create`] for keys in the clear, where only a drive that says it keeps no
/// permissions (FAT, exFAT) gets the file as it makes it, and that is logged.
/// Anything else that keeps the file from its access is an error, and leaves none.
pub(super) fn create_where_kept(path: &Path) -> io::Result<File> {
    let refused = [ERROR_INVALID_OWNER, ERROR_NOT_SUPPORTED].map(|e| Some(e as i32));
    let at = resolved(path)?;
    let (file, error) = match make(&at) {
        Ok(made) => made,
        // Some such drives refuse the access instead of leaving it out.
        Err(error) if refused.contains(&error.raw_os_error()) => (create_plain(&at)?, Some(error)),
        Err(error) => return Err(error),
    };
    if let Some(error) = error {
        if !matches!(keeps_permissions(&file), Ok(false)) {
            return Err(discard(file, &at, error));
        }
        tracing::warn!(%error, "the drive of a private file keeps no permissions");
    }
    Ok(file)
}

fn create_plain(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Whether the drive of `file` keeps access lists at all.
fn keeps_permissions(file: &File) -> io::Result<bool> {
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if drive::now().keeps_none() {
        return Ok(false);
    }
    let mut flags = 0;
    // SAFETY: The handle is live, `flags` is writable, and the rest is not asked for.
    unsafe {
        checked(GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        ))?;
    }
    Ok(flags & FILE_PERSISTENT_ACLS != 0)
}

fn open_new(at: &Path) -> io::Result<File> {
    let mut wide: Vec<_> = at.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in file name",
        ));
    }
    wide.push(0);

    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if drive::now().refuses() {
        return Err(io::Error::from_raw_os_error(ERROR_INVALID_OWNER as i32));
    }
    with_allowed(|sids| {
        const ACE_BYTES: usize =
            size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + SECURITY_MAX_SID_SIZE as usize;
        const ACL_BYTES: usize = size_of::<ACL>() + 3 * ACE_BYTES;
        let mut acl = [0u32; ACL_BYTES.div_ceil(size_of::<u32>())];
        let acl_len = size_of_val(&acl) as u32;
        let acl = acl.as_mut_ptr().cast();
        let mut descriptor = MaybeUninit::<SECURITY_DESCRIPTOR>::uninit();
        let descriptor = descriptor.as_mut_ptr().cast::<c_void>();
        // SAFETY: The ACL, SIDs and descriptor live until CreateFileW returns.
        // Each initialization is checked before passing the object on.
        unsafe {
            checked(InitializeAcl(acl, acl_len, ACL_REVISION))?;
            for sid in sids {
                checked(AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, sid))?;
            }
            checked(InitializeSecurityDescriptor(
                descriptor,
                SECURITY_DESCRIPTOR_REVISION,
            ))?;
            checked(SetSecurityDescriptorOwner(descriptor, sids[0], 0))?;
            checked(SetSecurityDescriptorDacl(descriptor, 1, acl, 0))?;
            checked(SetSecurityDescriptorControl(
                descriptor,
                SE_DACL_PROTECTED,
                SE_DACL_PROTECTED,
            ))?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let file = CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                &attributes,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(File::from_raw_handle(file))
        }
    })
}

pub(super) fn check(path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    with_allowed(|sids| verify(&file, sids))
}

struct LocalDescriptor(*mut c_void);

impl Drop for LocalDescriptor {
    fn drop(&mut self) {
        // SAFETY: GetSecurityInfo returns a LocalAlloc allocation, or NULL.
        unsafe { LocalFree(self.0) };
    }
}

/// An error unless the user owns `file`, and its access list names `sids`, each
/// once with all rights, nobody else, and nothing that its folder gave it.
fn verify(file: &File, sids: [PSID; 3]) -> io::Result<()> {
    let denied = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the destination did not retain the file's own permissions",
        )
    };
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if drive::now().changes() {
        return Err(denied());
    }
    let (mut owner, mut dacl) = (null_mut(), null_mut());
    let mut descriptor = LocalDescriptor(null_mut());
    // SAFETY: The handle and token SID are live. The output descriptor owns
    // the returned SID and ACL and stays live until all checks have finished.
    unsafe {
        let status = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor.0,
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        if descriptor.0.is_null() || owner.is_null() || dacl.is_null() {
            return Err(denied());
        }
        let (mut control, mut revision) = (0, 0);
        checked(GetSecurityDescriptorControl(
            descriptor.0,
            &mut control,
            &mut revision,
        ))?;
        if control & SE_DACL_PROTECTED == 0
            || EqualSid(owner, sids[0]) == 0
            || usize::from((*dacl).AceCount) != sids.len()
        {
            return Err(denied());
        }
        // In the order they were given in, which Windows keeps.
        for (index, sid) in sids.into_iter().enumerate() {
            let mut ace = null_mut();
            checked(GetAce(dacl, index as u32, &mut ace))?;
            let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
            if u32::from((*ace).Header.AceType) != ACCESS_ALLOWED_ACE_TYPE
                || u32::from((*ace).Header.AceFlags) & INHERITED_ACE != 0
                || (*ace).Mask != FILE_ALL_ACCESS
                || EqualSid((&raw mut (*ace).SidStart).cast(), sid) == 0
            {
                return Err(denied());
            }
        }
    }
    Ok(())
}

/// Tests: what the drive does with the access of the files this thread makes.
#[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
pub mod drive {
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Drive {
        KeepsIt,
        /// A server that keeps access lists, but refuses this one.
        RefusesTheOwner,
        /// A server that keeps access lists, and changes this one.
        ChangesTheList,
        /// FAT, where it refuses the access.
        KeepsNoneAndRefuses,
        /// FAT, where it leaves the access out.
        KeepsNone,
    }

    thread_local! {
        static DRIVE: Cell<Drive> = const { Cell::new(Drive::KeepsIt) };
    }

    /// Runs `f` with every drive being `drive` for this thread.
    pub fn with<T>(drive: Drive, f: impl FnOnce() -> T) -> T {
        struct Back(Drive);
        impl Drop for Back {
            fn drop(&mut self) {
                DRIVE.set(self.0);
            }
        }
        let _back = Back(DRIVE.replace(drive));
        f()
    }

    pub(super) fn now() -> Drive {
        DRIVE.get()
    }

    impl Drive {
        pub(super) fn refuses(self) -> bool {
            matches!(self, Self::RefusesTheOwner | Self::KeepsNoneAndRefuses)
        }

        pub(super) fn changes(self) -> bool {
            matches!(self, Self::ChangesTheList | Self::KeepsNone)
        }

        pub(super) fn keeps_none(self) -> bool {
            matches!(self, Self::KeepsNone | Self::KeepsNoneAndRefuses)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::drive::{Drive, with};
    use super::*;
    use std::io::Write;

    /// A server that keeps access lists, but not this one: what is sealed is
    /// written all the same, and keys in the clear are not. Neither touches a file
    /// that has the name already.
    #[test]
    fn a_server_that_does_not_keep_the_access_gets_only_what_is_sealed() {
        for drive in [Drive::RefusesTheOwner, Drive::ChangesTheList] {
            let dir = dw_testutil::private_tempdir();
            let path = |name: &str| dir.path().join(name);
            with(drive, || {
                let mut sealed = crate::create_new_sealed(&path("sealed")).unwrap();
                sealed.write_all(b"sealed").unwrap();
                drop(sealed);
                assert!(
                    crate::create_new_private(&path("clear")).is_err(),
                    "{drive:?}"
                );
                assert!(!path("clear").exists(), "{drive:?}");
                std::fs::write(path("taken"), b"another's").unwrap();
                for create in [crate::create_new_sealed, crate::create_new_private] {
                    let taken = create(&path("taken")).unwrap_err();
                    assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists, "{drive:?}");
                }
            });
            assert_eq!(std::fs::read(path("taken")).unwrap(), b"another's");
            assert_eq!(std::fs::read(path("sealed")).unwrap(), b"sealed");
        }
    }

    /// A drive that keeps no permissions at all, whether it refuses the access or
    /// leaves it out: keys in the clear are written there, as the user chose it. What
    /// the app saves by itself is not, and a name that is taken stays as it is.
    #[test]
    fn a_drive_without_permissions_gets_keys_in_the_clear() {
        for drive in [Drive::KeepsNoneAndRefuses, Drive::KeepsNone] {
            let dir = dw_testutil::private_tempdir();
            let path = |name: &str| dir.path().join(name);
            with(drive, || {
                let mut clear = crate::create_new_private(&path("clear")).unwrap();
                clear.write_all(b"clear").unwrap();
                drop(clear);
                let taken = crate::create_new_private(&path("clear")).unwrap_err();
                assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists, "{drive:?}");
                assert!(
                    crate::create_new_owner_only(&path("own")).is_err(),
                    "{drive:?}"
                );
            });
            assert!(!path("own").exists(), "{drive:?}");
            assert_eq!(std::fs::read(path("clear")).unwrap(), b"clear");
        }
    }

    /// Lets everyone read and change the files made in `dir` from now on.
    fn share(dir: &Path) {
        let open = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/grant", "*S-1-1-0:(OI)(CI)F"])
            .output()
            .unwrap();
        assert!(open.status.success(), "{open:?}");
    }

    /// What `icacls` prints of the access to `path`.
    fn listed(path: &Path) -> String {
        let out = std::process::Command::new("icacls").arg(path).output();
        String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
    }

    #[test]
    fn a_renamed_export_has_only_its_own_access() {
        let dir = dw_testutil::private_tempdir();
        let part = dir.path().join("export.part");
        let output = dir.path().join("export.dat");
        let mut file = crate::create_new_owner_only(&part).unwrap();
        file.write_all(b"fixture").unwrap();
        file.sync_all().unwrap();
        drop(file);
        std::fs::rename(part, &output).unwrap();
        check(&output).unwrap();
    }

    /// In a folder open to everyone: the file has its access from the moment it is
    /// there, put over a file that others may read, and linked to a new name, as the
    /// wallet's own writers do. Windows' own tool names the three and nobody else,
    /// and nothing inherited.
    #[test]
    fn a_private_file_keeps_its_access_over_another_and_under_another_name() {
        let dir = dw_testutil::private_tempdir();
        share(dir.path());
        let path = |name: &str| dir.path().join(name);
        std::fs::write(path("open"), b"old").unwrap();
        assert!(check(&path("open")).is_err());
        assert!(
            listed(&path("open")).contains("(I)"),
            "{}",
            listed(&path("open"))
        );
        let file = crate::create_new_sealed(&path("new")).unwrap();
        with_allowed(|sids| verify(&file, sids)).unwrap();
        drop(file);
        crate::rename_write_through(&path("new"), &path("open"), true).unwrap();
        check(&path("open")).unwrap();
        std::fs::hard_link(path("open"), path("linked")).unwrap();
        check(&path("linked")).unwrap();
        for create in [crate::create_new_sealed, crate::create_new_private] {
            let taken = create(&path("linked")).unwrap_err();
            assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        }
        drop(crate::create_new_private(&path("clear")).unwrap());
        check(&path("clear")).unwrap();
        check(&path("linked")).unwrap();
        let access = listed(&path("open"));
        assert_eq!(access.matches(":(F)").count(), 3, "{access}");
        assert!(!access.contains("(I)"), "{access}");
    }

    /// The drive of the tests keeps access lists, so a file there that has none of
    /// its own is an error, not the case of a drive that keeps none.
    #[test]
    fn a_drive_that_keeps_permissions_is_told_apart() {
        let dir = dw_testutil::private_tempdir();
        let file = File::create(dir.path().join("plain")).unwrap();
        assert!(keeps_permissions(&file).unwrap());
    }

    /// Prints who has access in the folder that holds the wallet, as a fact for
    /// whoever changes the list here.
    #[test]
    #[ignore = "prints the access of this computer's profile folder"]
    fn print_the_profile_folders_access() {
        for folder in ["APPDATA", "LOCALAPPDATA"] {
            let folder = std::path::PathBuf::from(std::env::var_os(folder).unwrap());
            let file = folder.join(format!("dw-fs-access-{}", std::process::id()));
            std::fs::write(&file, b"x").unwrap();
            println!("{}{}", listed(&folder), listed(&file));
            std::fs::remove_file(&file).unwrap();
        }
    }
}
