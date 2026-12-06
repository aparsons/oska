// SPDX-License-Identifier: Apache-2.0
//! [`Dir`] on Windows: `NtCreateFile` relative to a directory handle, one
//! component at a time, never following a reparse point.
//!
//! `NtCreateFile` takes the handle of a root directory and a name to open
//! beneath it, which is the only race-free way Windows has to open a path
//! component by component. Every name is opened with
//! `FILE_OPEN_REPARSE_POINT`, so a reparse point (a symlink, a junction or
//! a mount point) is opened itself rather than followed, and is then
//! refused from its attributes, read from the open handle. A file is also
//! refused when it has more than one link. The refusals are worded as on
//! Unix, where a reparse point's place is taken by a symlink.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use crate::refusal;
use crate::{Kind, Meta};

/// Fill `buf` from the operating system's secure random source
/// (`ProcessPrng`).
pub fn fill_random(buf: &mut [u8]) -> io::Result<()> {
    // SAFETY: `buf` is a live, writable buffer of exactly the length
    // passed.
    let ok = unsafe { nt::process_prng(buf.as_mut_ptr(), buf.len()) };
    if ok == 0 {
        return Err(io::Error::other("the system's random source failed"));
    }
    Ok(())
}

/// The DNS servers of the adapters that are up, in the order Windows
/// asks them, as address literals: what `GetAdaptersAddresses`
/// (`iphlpapi.dll`) reports, read by
/// [`servers_from_adapter_addresses`](crate::net::servers_from_adapter_addresses).
pub fn system_name_servers() -> io::Result<Vec<String>> {
    // `GAA_FLAG_SKIP_UNICAST` (0x1) `| SKIP_ANYCAST` (0x2) `|
    // SKIP_MULTICAST` (0x4) `| SKIP_FRIENDLY_NAME` (0x20): only the DNS
    // server lists are wanted. (0x8 is `SKIP_DNS_SERVER`.)
    const FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x20;
    const AF_UNSPEC: u32 = 0;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    let unreadable = || io::Error::other("the system's DNS servers cannot be read");
    // A first call with no buffer says how much is needed; the adapters can
    // change between calls, so a buffer that proves too small is asked for
    // again, a few times.
    let mut size: u32 = 0;
    // SAFETY: a null buffer with `size` 0 is the documented way to ask for
    // the size: the function writes only `size`.
    let mut result = unsafe {
        nt::get_adapters_addresses(
            AF_UNSPEC,
            FLAGS,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    for _ in 0..4 {
        if result != ERROR_BUFFER_OVERFLOW || size == 0 || size > 1 << 20 {
            break;
        }
        // 8-byte units, so the pointers inside are aligned.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: `buffer` is writable for at least `size` bytes, as the
        // last call asked.
        result = unsafe {
            nt::get_adapters_addresses(
                AF_UNSPEC,
                FLAGS,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result == 0 {
            let base = buffer.as_ptr() as usize;
            let bytes: Vec<u8> = buffer.iter().flat_map(|word| word.to_le_bytes()).collect();
            return Ok(crate::net::servers_from_adapter_addresses(&bytes, base));
        }
    }
    // No adapter at all is `ERROR_NO_DATA` (232): no servers, not a failure.
    if result == 232 {
        return Ok(Vec::new());
    }
    Err(unreadable())
}

/// The declarations from `ntdll` this crate uses, with their values from
/// the Windows SDK's headers (`winternl.h`, `ntifs.h`, `winnt.h`), for
/// x86_64 Windows, the one Windows target Oska releases for.
mod nt {
    use std::ffi::c_void;

    /// A `HANDLE`.
    pub type Handle = *mut c_void;

    /// An `NTSTATUS`: negative for an error, as `NT_SUCCESS` tests.
    pub type NtStatus = i32;

    /// `UNICODE_STRING`: UTF-16, not NUL-terminated, its length in bytes.
    #[repr(C)]
    pub struct UnicodeString {
        pub length: u16,
        pub maximum_length: u16,
        pub buffer: *const u16,
    }

    /// `OBJECT_ATTRIBUTES`: what to open, a name beneath `root_directory`.
    #[repr(C)]
    pub struct ObjectAttributes {
        pub length: u32,
        pub root_directory: Handle,
        pub object_name: *const UnicodeString,
        pub attributes: u32,
        pub security_descriptor: *mut c_void,
        pub security_quality_of_service: *mut c_void,
    }

    /// `IO_STATUS_BLOCK`: the status, a pointer-sized union, and the
    /// number of bytes an operation returned.
    #[repr(C)]
    #[derive(Default)]
    pub struct IoStatusBlock {
        pub status: usize,
        pub information: usize,
    }

    /// `FILE_BASIC_INFORMATION`: four times, then the attributes.
    #[repr(C)]
    #[derive(Default)]
    pub struct FileBasicInformation {
        pub creation_time: i64,
        pub last_access_time: i64,
        pub last_write_time: i64,
        pub change_time: i64,
        pub file_attributes: u32,
    }

    /// `FILE_STANDARD_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    pub struct FileStandardInformation {
        pub allocation_size: i64,
        pub end_of_file: i64,
        pub number_of_links: u32,
        pub delete_pending: u8,
        pub directory: u8,
    }

    // Linked by name, with no import library: `ntdll` is in every Windows
    // process.
    #[link(name = "ntdll", kind = "raw-dylib")]
    extern "system" {
        /// `NtCreateFile`: open or create `object_attributes`' name
        /// beneath its root directory, writing the new handle to
        /// `file_handle`.
        #[link_name = "NtCreateFile"]
        pub fn create_file(
            file_handle: *mut Handle,
            desired_access: u32,
            object_attributes: *const ObjectAttributes,
            io_status_block: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            create_disposition: u32,
            create_options: u32,
            ea_buffer: *mut c_void,
            ea_length: u32,
        ) -> NtStatus;

        /// `NtQueryInformationFile`: write `length` bytes at most of the
        /// information of class `class` about `file_handle`.
        #[link_name = "NtQueryInformationFile"]
        pub fn query_information_file(
            file_handle: Handle,
            io_status_block: *mut IoStatusBlock,
            file_information: *mut c_void,
            length: u32,
            class: u32,
        ) -> NtStatus;

        /// `NtQueryDirectoryFile`, synchronously: write the next entries
        /// of the directory `file_handle` to `file_information`, from its
        /// first when `restart_scan` is set.
        #[link_name = "NtQueryDirectoryFile"]
        pub fn query_directory_file(
            file_handle: Handle,
            event: Handle,
            apc_routine: *mut c_void,
            apc_context: *mut c_void,
            io_status_block: *mut IoStatusBlock,
            file_information: *mut c_void,
            length: u32,
            class: u32,
            return_single_entry: u8,
            file_name: *const UnicodeString,
            restart_scan: u8,
        ) -> NtStatus;

        /// `NtSetInformationFile`: set the information of class `class`,
        /// `length` bytes of it at `file_information`, of `file_handle`.
        #[link_name = "NtSetInformationFile"]
        pub fn set_information_file(
            file_handle: Handle,
            io_status_block: *mut IoStatusBlock,
            file_information: *const c_void,
            length: u32,
            class: u32,
        ) -> NtStatus;

        /// `RtlNtStatusToDosError`: the Win32 error code for a status.
        #[link_name = "RtlNtStatusToDosError"]
        pub fn status_to_error(status: NtStatus) -> u32;
    }

    // `ProcessPrng` is in `bcryptprimitives.dll`, which every Windows
    // process can load; it is the system's secure random source.
    #[link(name = "bcryptprimitives", kind = "raw-dylib")]
    extern "system" {
        /// `ProcessPrng`: fill `buffer` with `length` random bytes. It
        /// returns nonzero, and always succeeds.
        #[link_name = "ProcessPrng"]
        pub fn process_prng(buffer: *mut u8, length: usize) -> i32;
    }

    // `GetAdaptersAddresses` is in `iphlpapi.dll`, which every Windows
    // process can load.
    #[link(name = "iphlpapi", kind = "raw-dylib")]
    extern "system" {
        /// `GetAdaptersAddresses(family, flags, reserved, addresses,
        /// size)`: 0 on success, `ERROR_BUFFER_OVERFLOW` (111) with the
        /// size needed in `size` when the buffer is too small, and
        /// `ERROR_NO_DATA` (232) when there is no adapter.
        #[link_name = "GetAdaptersAddresses"]
        pub fn get_adapters_addresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            addresses: *mut u8,
            size: *mut u32,
        ) -> u32;
    }

    // Access rights.
    pub const FILE_LIST_DIRECTORY: u32 = 0x0001;
    pub const FILE_TRAVERSE: u32 = 0x0020;
    pub const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const FILE_GENERIC_READ: u32 = 0x0012_0089;
    pub const FILE_GENERIC_WRITE: u32 = 0x0012_0116;
    pub const FILE_WRITE_DATA: u32 = 0x0002;
    pub const DELETE: u32 = 0x0001_0000;

    /// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`: as on
    /// Unix, an open handle keeps no one from renaming or deleting.
    pub const FILE_SHARE_ALL: u32 = 0x7;

    // Dispositions.
    pub const FILE_OPEN: u32 = 1;
    pub const FILE_CREATE: u32 = 2;
    pub const FILE_OPEN_IF: u32 = 3;

    // Options.
    pub const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
    pub const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
    pub const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    /// `OBJ_CASE_INSENSITIVE`: names match as Windows' own opens match
    /// them.
    pub const OBJ_CASE_INSENSITIVE: u32 = 0x40;

    // Attributes.
    pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

    /// `FILE_FLAG_BACKUP_SEMANTICS`, which `CreateFileW` needs to open a
    /// directory.
    pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    // Information classes.
    pub const FILE_BASIC_INFORMATION: u32 = 4;
    pub const FILE_STANDARD_INFORMATION: u32 = 5;
    pub const FILE_NAMES_INFORMATION: u32 = 12;
    pub const FILE_RENAME_INFORMATION: u32 = 10;
    pub const FILE_DISPOSITION_INFORMATION: u32 = 13;

    /// `ERROR_DIRECTORY`, the Win32 error for a directory expected and
    /// not found.
    pub const ERROR_DIRECTORY: i32 = 267;

    /// `ERROR_SHARING_VIOLATION`: an open that another open's sharing
    /// forbids.
    pub const ERROR_SHARING_VIOLATION: i32 = 32;

    // Statuses, as the `NTSTATUS` bits.
    pub const STATUS_NO_MORE_FILES: NtStatus = 0x8000_0006_u32 as NtStatus;
    pub const STATUS_NO_SUCH_FILE: NtStatus = 0xC000_000F_u32 as NtStatus;

    /// The access a directory is opened with: to list it, to open names
    /// beneath it, and to read its attributes.
    pub const DIRECTORY: u32 =
        FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;

    /// The access a file is opened with to read it.
    pub const FILE_READ: u32 = FILE_GENERIC_READ;

    /// The access a file is opened with to write it, and to read its
    /// attributes.
    pub const FILE_WRITE: u32 = FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES;

    /// The access a file is opened with to append to it: as to write it,
    /// but without the right to write anywhere else than the end.
    pub const FILE_APPEND: u32 = (FILE_GENERIC_WRITE & !FILE_WRITE_DATA) | FILE_READ_ATTRIBUTES;

    /// The access a name is opened with to remove it or move it.
    pub const REMOVE: u32 = DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;

    /// The access a name is opened with only to see what it is.
    pub const ATTRIBUTES_ONLY: u32 = FILE_READ_ATTRIBUTES | SYNCHRONIZE;
}

/// An open directory: the root of a confined capability, or a directory
/// beneath one. Dropping it closes the handle.
#[derive(Debug)]
pub struct Dir {
    handle: OwnedHandle,
}

impl Dir {
    /// Open the directory at `path`, relative to the working directory
    /// when it is not absolute, following reparse points in every
    /// component as any open by path does: `path` is the caller's trusted
    /// choice.
    ///
    /// A caller that must refuse a reparse point as the last component
    /// opens the parent with this, then the last name with
    /// [`Dir::open_dir`] or [`Dir::open_file`].
    pub fn open(path: &Path) -> io::Result<Dir> {
        let named = |error: io::Error| refusal::at(&path.display().to_string(), error);
        if path.as_os_str().is_empty() {
            return Err(refusal::empty_path());
        }
        let file = std::fs::OpenOptions::new()
            .access_mode(nt::DIRECTORY)
            .share_mode(nt::FILE_SHARE_ALL)
            .custom_flags(nt::FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .map_err(named)?;
        let handle = OwnedHandle::from(file);
        if !info(&handle).map_err(named)?.is_dir() {
            return Err(named(io::Error::from_raw_os_error(nt::ERROR_DIRECTORY)));
        }
        Ok(Dir { handle })
    }

    /// The directory reached by walking `names` beneath this one, each a
    /// directory and none a reparse point. With no names, a new handle
    /// for this directory.
    ///
    /// Each name must be one plain component: not empty, `.` or `..`, and
    /// holding no `/`, `\`, `:` or NUL. The caller resolves `..` on the
    /// path as written, before the walk, so the walk never climbs.
    pub fn open_dir<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<Dir> {
        let Some((last, parents)) = names.split_last() else {
            return Ok(Dir {
                handle: self.handle.try_clone()?,
            });
        };
        let parent = self.walk(parents)?;
        let handle = open_dir_name(parent.as_ref().unwrap_or(self), last.as_ref(), names)?;
        Ok(Dir { handle })
    }

    /// The regular file reached by walking `names` beneath this one, open
    /// for reading: every name before the last a directory, and none a
    /// reparse point. Names are as for [`Dir::open_dir`]; there must be
    /// one.
    pub fn open_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<File> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let parent = self.walk(parents)?;
        let (handle, info) = open_name(
            parent.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::FILE_READ,
            names,
        )?;
        lone_file(handle, info, names)
    }

    /// The regular file reached by walking `names` beneath this one, open
    /// for writing and emptied: created when nothing is there. Every name
    /// before the last is a directory, and none is a reparse point, the
    /// last included, so a write never goes through one. Names are as for
    /// [`Dir::open_dir`]; there must be one.
    pub fn create_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<File> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let parent = self.walk(parents)?;
        let (handle, info) = open_name(
            parent.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::FILE_WRITE,
            names,
        )?;
        // Emptied only once it is known to be a regular file with one
        // link: never a directory, or a file outside reached by a hard
        // link.
        let file = lone_file(handle, info, names)?;
        file.set_len(0)?;
        Ok(file)
    }

    /// [`Dir::create_file`] for a file that holds a secret. Windows has no
    /// mode to set: the file keeps the access control list it inherits
    /// from the directory that holds it, which is as private as that
    /// directory (the user's profile folders are readable by the user,
    /// the system and administrators only). Nothing more is promised.
    pub fn create_private_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<File> {
        self.create_file(names)
    }

    /// Create the directory reached by walking `names` beneath this one.
    /// A directory already there is kept; anything else there, a reparse
    /// point included, is an error. Every name before the last is a
    /// directory, and none is a reparse point. Names are as for
    /// [`Dir::open_dir`]; there must be one.
    pub fn create_dir<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<()> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let walked = self.walk(parents)?;
        let parent = walked.as_ref().unwrap_or(self);
        // `FILE_CREATE` never follows a reparse point at the name: one
        // there, dangling or not, makes it fail as a name already taken.
        // What is there is kept if it is a directory and not a reparse
        // point.
        match open_at(parent, &plain_name(last.as_ref())?, Open::NEW_DIRECTORY) {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                open_dir_name(parent, last.as_ref(), names).map(drop)
            }
            Err(error) => Err(refused(parent, last.as_ref(), error, names)),
        }
    }

    /// Take an exclusive lock on this directory: the lock file
    /// [`crate::LOCK_NAME`] beneath it, created when it is missing and
    /// never emptied, opened like any file written beneath a `Dir` and
    /// with no sharing, so no other open of it succeeds while the
    /// returned file lives. Dropping the file releases the lock, and the
    /// system releases it when the process ends. A lock already held is
    /// the error [`refusal::lock_held`].
    pub fn lock(&self) -> io::Result<File> {
        let names = [crate::LOCK_NAME];
        let name = plain_name(OsStr::new(crate::LOCK_NAME))?;
        let handle = match open_at(self, &name, Open::LOCK) {
            Ok(handle) => handle,
            Err(error) if error.raw_os_error() == Some(nt::ERROR_SHARING_VIOLATION) => {
                return Err(refusal::lock_held())
            }
            Err(error) => return Err(refused(self, OsStr::new(crate::LOCK_NAME), error, &names)),
        };
        let info = info(&handle)?;
        if info.is_reparse_point() {
            return Err(refusal::symlink(crate::LOCK_NAME));
        }
        lone_file(handle, info, &names)
    }

    /// Whether anything is at the path `names` reach beneath this one:
    /// `false` when a name, or a directory before it, is not there, and
    /// no names ask about this directory itself. A reparse point anywhere
    /// on the way is refused, as for a read.
    pub fn exists<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<bool> {
        let Some((last, parents)) = names.split_last() else {
            return Ok(true);
        };
        let walked = match self.walk(parents) {
            Ok(walked) => walked,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let parent = walked.as_ref().unwrap_or(self);
        match open_name(parent, last.as_ref(), Open::ATTRIBUTES_ONLY, names) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// What the path `names` reach beneath this one is, and for a regular
    /// file its size. A reparse point is refused, and so is a regular
    /// file with another hard link, as for a read. No names describe this
    /// directory itself.
    pub fn metadata<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<Meta> {
        let info = match names.split_last() {
            None => info(&self.handle)?,
            Some((last, parents)) => {
                let parent = self.walk(parents)?;
                open_name(
                    parent.as_ref().unwrap_or(self),
                    last.as_ref(),
                    Open::ATTRIBUTES_ONLY,
                    names,
                )?
                .1
            }
        };
        if info.is_dir() {
            return Ok(Meta {
                kind: Kind::Directory,
                size: 0,
            });
        }
        if info.links > 1 {
            return Err(refusal::hard_linked(names));
        }
        Ok(Meta {
            kind: Kind::File,
            size: info.size,
        })
    }

    /// The regular file reached by walking `names` beneath this one, open
    /// for appending: created when nothing is there, and never emptied.
    /// Names, reparse points and hard links are as for
    /// [`Dir::create_file`].
    pub fn append_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<File> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let parent = self.walk(parents)?;
        let (handle, info) = open_name(
            parent.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::FILE_APPEND,
            names,
        )?;
        lone_file(handle, info, names)
    }

    /// Flush the regular file reached by walking `names` beneath this one,
    /// data and metadata, to stable storage (`File::sync_all`, which is
    /// `FlushFileBuffers`). It is opened for writing, which that call
    /// needs, but never created or changed; a reparse point, a directory
    /// and a file with another hard link are refused, as for a read.
    pub fn sync_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<()> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let parent = self.walk(parents)?;
        let (handle, info) = open_name(
            parent.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::FILE_SYNC,
            names,
        )?;
        lone_file(handle, info, names)?
            .sync_all()
            .map_err(|error| refusal::at(&refusal::joined(names), error))
    }

    /// Flush this directory with `FlushFileBuffers` on a new handle of it
    /// opened with write access, which that call needs. Windows has no
    /// documented promise that this makes a rename durable (see
    /// `docs/runtime.md`); NTFS journals the change itself, and this asks
    /// for what the system offers.
    pub fn sync(&self) -> io::Result<()> {
        File::from(open_at(self, &[], Open::DIRECTORY_SYNC)?).sync_all()
    }

    /// Remove the regular file reached by walking `names` beneath this
    /// one. A reparse point, a directory and a file with another hard link
    /// are refused, as for a read, so a removal never reaches past the
    /// walk. Names are as for [`Dir::open_dir`]; there must be one.
    pub fn delete_file<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<()> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let walked = self.walk(parents)?;
        let (handle, info) = open_name(
            walked.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::REMOVE,
            names,
        )?;
        let handle = lone_file(handle, info, names).map(OwnedHandle::from)?;
        mark_for_deletion(&handle).map_err(|error| refusal::at(&refusal::joined(names), error))
    }

    /// Remove the empty directory reached by walking `names` beneath this
    /// one. A reparse point is refused, and so is a directory with
    /// anything in it. Names are as for [`Dir::open_dir`]; there must be
    /// one.
    pub fn delete_dir<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<()> {
        let (last, parents) = names.split_last().ok_or_else(refusal::no_name)?;
        let walked = self.walk(parents)?;
        let (handle, info) = open_name(
            walked.as_ref().unwrap_or(self),
            last.as_ref(),
            Open::REMOVE,
            names,
        )?;
        if !info.is_dir() {
            return Err(refusal::symlink_or_not_a_directory(&refusal::joined(names)));
        }
        mark_for_deletion(&handle).map_err(|error| refusal::at(&refusal::joined(names), error))
    }

    /// Move the regular file reached by walking `from` beneath this one to
    /// the path `to` reaches beneath it, replacing a regular file already
    /// there. Both walks stay beneath this directory; every name before
    /// the last is a directory. A reparse point, a directory or a file
    /// with another hard link at either name is refused. Moving a file to
    /// its own name changes nothing.
    pub fn move_file<N: AsRef<OsStr>, M: AsRef<OsStr>>(
        &self,
        from: &[N],
        to: &[M],
    ) -> io::Result<()> {
        let (from_last, from_parents) = from.split_last().ok_or_else(refusal::no_name)?;
        let (to_last, to_parents) = to.split_last().ok_or_else(refusal::no_name)?;
        let from_walked = self.walk(from_parents)?;
        let (handle, info) = open_name(
            from_walked.as_ref().unwrap_or(self),
            from_last.as_ref(),
            Open::REMOVE,
            from,
        )?;
        let handle = lone_file(handle, info, from).map(OwnedHandle::from)?;
        let to_walked = self.walk(to_parents)?;
        let to_dir = to_walked.as_ref().unwrap_or(self);
        match open_name(to_dir, to_last.as_ref(), Open::ATTRIBUTES_ONLY, to) {
            Ok((there, info)) => {
                lone_file(there, info, to)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if refusal::joined(from) == refusal::joined(to) {
            return Ok(());
        }
        // The directory the file moves into, opened again with the right to
        // add files to it, which a rename into it needs; the handle that
        // walking gave only lets a directory be listed and walked.
        let target = Dir {
            handle: open_at(to_dir, &[], Open::DIRECTORY_SYNC)
                .map_err(|error| refusal::at(&refusal::joined(to), error))?,
        };
        rename_to(&handle, &target, &plain_name(to_last.as_ref())?)
            .map_err(|error| refusal::at(&refusal::joined(from), error))
    }

    /// The names of the entries of this directory, in the order the
    /// directory gives them, without `.` and `..`. No entry is followed:
    /// a reparse point is listed by its own name.
    pub fn entries(&self) -> io::Result<Vec<OsString>> {
        // A new handle of this directory, opened by the empty name beneath
        // it, so the listing starts at its beginning and moves no other
        // handle's place in it.
        let listing = open_at(self, &[], Open::DIRECTORY)?;
        // `u64`s, so the entries in it are aligned as `ntdll` writes them.
        let mut buffer = vec![0u64; 8192];
        let mut names = Vec::new();
        // The bytes of the words a call filled, reused from call to call.
        let mut filled = Vec::new();
        let length = byte_length(buffer.len().saturating_mul(8))?;
        let mut restart = 1;
        loop {
            let mut status = nt::IoStatusBlock::default();
            // SAFETY: `listing` is a live directory handle, opened for
            // listing and for synchronous I/O, so the call returns only
            // once it is done. `buffer` is writable for the length given,
            // in bytes, and outlives the call. No event, APC or name to
            // match is passed.
            let result = unsafe {
                nt::query_directory_file(
                    listing.as_raw_handle(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut status,
                    buffer.as_mut_ptr().cast(),
                    length,
                    nt::FILE_NAMES_INFORMATION,
                    0,
                    std::ptr::null(),
                    restart,
                )
            };
            restart = 0;
            if result == nt::STATUS_NO_MORE_FILES || result == nt::STATUS_NO_SUCH_FILE {
                return Ok(names);
            }
            checked(result)?;
            if status.information == 0 {
                return Ok(names);
            }
            // Only the bytes the call filled, not the whole buffer.
            let words = buffer
                .get(..status.information.div_ceil(8))
                .ok_or_else(malformed)?;
            filled.clear();
            filled.extend(words.iter().flat_map(|word| word.to_ne_bytes()));
            filled.truncate(status.information);
            for name in entry_names(&filled)? {
                if name != "." && name != ".." {
                    names.push(name);
                }
            }
        }
    }

    /// The directory reached by walking `names`, or `None` for this one.
    fn walk<N: AsRef<OsStr>>(&self, names: &[N]) -> io::Result<Option<Dir>> {
        let mut at: Option<Dir> = None;
        for (walked, name) in names.iter().enumerate() {
            let handle = open_dir_name(
                at.as_ref().unwrap_or(self),
                name.as_ref(),
                names.get(..=walked).unwrap_or(names),
            )?;
            at = Some(Dir { handle });
        }
        Ok(at)
    }
}

/// How [`open_at`] opens a name: the access asked for, what to do when
/// it exists or not, and whether it must be a directory.
#[derive(Clone, Copy)]
struct Open {
    access: u32,
    disposition: u32,
    options: u32,
    /// What other opens may do while this one lives.
    share: u32,
}

impl Open {
    /// An existing directory, to walk beneath or list.
    const DIRECTORY: Open = Open {
        access: nt::DIRECTORY,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// A new directory, and an error if anything is at its name.
    const NEW_DIRECTORY: Open = Open {
        access: nt::DIRECTORY,
        disposition: nt::FILE_CREATE,
        options: nt::FILE_DIRECTORY_FILE,
        share: nt::FILE_SHARE_ALL,
    };

    /// An existing file, to read.
    const FILE_READ: Open = Open {
        access: nt::FILE_READ,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// A file to write, created when nothing is at its name. Not
    /// emptied: [`Dir::create_file`] empties it only once it is known to
    /// be a regular one.
    const FILE_WRITE: Open = Open {
        access: nt::FILE_WRITE,
        disposition: nt::FILE_OPEN_IF,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// The lock file: as [`Open::FILE_WRITE`], but no other open of it
    /// may share it, so a second open fails while this one lives.
    const LOCK: Open = Open {
        access: nt::FILE_WRITE,
        disposition: nt::FILE_OPEN_IF,
        options: 0,
        share: 0,
    };

    /// A file to append to, created when nothing is at its name.
    const FILE_APPEND: Open = Open {
        access: nt::FILE_APPEND,
        disposition: nt::FILE_OPEN_IF,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// An existing file, to flush: opened for writing, which
    /// `FlushFileBuffers` needs, and never created.
    const FILE_SYNC: Open = Open {
        access: nt::FILE_WRITE,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// A directory, to flush or to move a file into: as [`Open::DIRECTORY`],
    /// with the right to add files and subdirectories, which
    /// `FlushFileBuffers` and a rename into it need.
    const DIRECTORY_SYNC: Open = Open {
        access: nt::DIRECTORY | nt::FILE_GENERIC_WRITE,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// An existing name, to remove or to move.
    const REMOVE: Open = Open {
        access: nt::REMOVE,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };

    /// Whatever is at a name, only to read its attributes.
    const ATTRIBUTES_ONLY: Open = Open {
        access: nt::ATTRIBUTES_ONLY,
        disposition: nt::FILE_OPEN,
        options: 0,
        share: nt::FILE_SHARE_ALL,
    };
}

/// What a handle's attributes say about what it opened.
#[derive(Clone, Copy)]
struct Info {
    attributes: u32,
    links: u32,
    size: u64,
}

impl Info {
    fn is_reparse_point(self) -> bool {
        self.attributes & nt::FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    fn is_dir(self) -> bool {
        self.attributes & nt::FILE_ATTRIBUTE_DIRECTORY != 0
    }
}

/// Open the single component `name` beneath `parent` as a directory,
/// refused when it is a reparse point or not a directory. `names` is the
/// walk so far, for messages.
fn open_dir_name<N: AsRef<OsStr>>(
    parent: &Dir,
    name: &OsStr,
    names: &[N],
) -> io::Result<OwnedHandle> {
    let (handle, info) = open_name(parent, name, Open::DIRECTORY, names)?;
    if !info.is_dir() {
        return Err(refusal::symlink_or_not_a_directory(&refusal::joined(names)));
    }
    Ok(handle)
}

/// Open the single component `name` beneath `parent` as `how` asks,
/// refused when it is a reparse point, with what it is. `names` is the
/// walk so far, for messages.
fn open_name<N: AsRef<OsStr>>(
    parent: &Dir,
    name: &OsStr,
    how: Open,
    names: &[N],
) -> io::Result<(OwnedHandle, Info)> {
    let handle = open_at(parent, &plain_name(name)?, how)
        .map_err(|error| refused(parent, name, error, names))?;
    let info = info(&handle)?;
    if info.is_reparse_point() {
        return Err(refusal::symlink(&refusal::joined(names)));
    }
    Ok((handle, info))
}

/// `error` from opening `name` beneath `parent`, with the walk so far,
/// `names`, named: a reparse point there said plainly, as an open that
/// asks for more than to look at it may fail for its own reasons.
fn refused<N: AsRef<OsStr>>(
    parent: &Dir,
    name: &OsStr,
    error: io::Error,
    names: &[N],
) -> io::Error {
    let path = refusal::joined(names);
    let there = plain_name(name).and_then(|name| open_at(parent, &name, Open::ATTRIBUTES_ONLY));
    match there.and_then(|handle| info(&handle)) {
        Ok(info) if info.is_reparse_point() => refusal::symlink(&path),
        _ => refusal::at(&path, error),
    }
}

/// Open `name`, UTF-16, beneath `parent` with `NtCreateFile`, as `how`
/// asks: an existing name, or one created when `how` says so. Never
/// follows a reparse point, and opens for synchronous I/O. The empty
/// name opens `parent` itself again.
fn open_at(parent: &Dir, name: &[u16], how: Open) -> io::Result<OwnedHandle> {
    let length = name
        .len()
        .checked_mul(2)
        .and_then(|bytes| u16::try_from(bytes).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a file name is too long"))?;
    let object_name = nt::UnicodeString {
        length,
        maximum_length: length,
        buffer: match name.is_empty() {
            true => std::ptr::null(),
            false => name.as_ptr(),
        },
    };
    let attributes = nt::ObjectAttributes {
        length: std::mem::size_of::<nt::ObjectAttributes>() as u32,
        root_directory: parent.handle.as_raw_handle(),
        object_name: &object_name,
        attributes: nt::OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut handle: nt::Handle = std::ptr::null_mut();
    let mut status = nt::IoStatusBlock::default();
    // SAFETY: `handle` and `status` are writable, and `attributes` and
    // the name it points to are valid and outlive the call: the name's
    // buffer holds `length` bytes, or is null with a length of 0.
    // `root_directory` is the handle of a live `Dir`, borrowed for the
    // call. No allocation size or extended attributes are passed.
    let result = unsafe {
        nt::create_file(
            &mut handle,
            how.access,
            &attributes,
            &mut status,
            std::ptr::null(),
            nt::FILE_ATTRIBUTE_NORMAL,
            how.share,
            how.disposition,
            how.options | nt::FILE_SYNCHRONOUS_IO_NONALERT | nt::FILE_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
            0,
        )
    };
    checked(result)?;
    // SAFETY: `NtCreateFile` succeeded, so `handle` is a new handle that
    // nothing else owns or will close.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The attributes and the number of links of what `handle` opened.
fn info(handle: &OwnedHandle) -> io::Result<Info> {
    let mut basic = nt::FileBasicInformation::default();
    let mut status = nt::IoStatusBlock::default();
    // SAFETY: `handle` is live, opened with `FILE_READ_ATTRIBUTES`, and
    // `basic` and `status` are writable for the call, `basic` for the
    // length given.
    let result = unsafe {
        nt::query_information_file(
            handle.as_raw_handle(),
            &mut status,
            (&mut basic as *mut nt::FileBasicInformation).cast(),
            std::mem::size_of::<nt::FileBasicInformation>() as u32,
            nt::FILE_BASIC_INFORMATION,
        )
    };
    checked(result)?;
    let mut standard = nt::FileStandardInformation::default();
    // SAFETY: as above, with `standard`.
    let result = unsafe {
        nt::query_information_file(
            handle.as_raw_handle(),
            &mut status,
            (&mut standard as *mut nt::FileStandardInformation).cast(),
            std::mem::size_of::<nt::FileStandardInformation>() as u32,
            nt::FILE_STANDARD_INFORMATION,
        )
    };
    checked(result)?;
    Ok(Info {
        attributes: basic.file_attributes,
        links: standard.number_of_links,
        size: u64::try_from(standard.end_of_file).unwrap_or(0),
    })
}

/// `Ok` for a status that is a success, or the error it stands for.
fn checked(status: nt::NtStatus) -> io::Result<()> {
    if status >= 0 {
        return Ok(());
    }
    // SAFETY: `RtlNtStatusToDosError` takes a status by value and only
    // computes the error code for it.
    let code = unsafe { nt::status_to_error(status) };
    Err(io::Error::from_raw_os_error(code as i32))
}

/// The names in `filled`, a run of `FILE_NAMES_INFORMATION` entries as
/// `NtQueryDirectoryFile` wrote them: each the offset of the next, or 0
/// for the last, its index, its name's length in bytes, and its name in
/// UTF-16.
fn entry_names(filled: &[u8]) -> io::Result<Vec<OsString>> {
    let word = |at: usize| -> io::Result<usize> {
        let bytes: [u8; 4] = filled
            .get(at..at.checked_add(4).ok_or_else(malformed)?)
            .ok_or_else(malformed)?
            .try_into()
            .map_err(|_| malformed())?;
        Ok(u32::from_ne_bytes(bytes) as usize)
    };
    let mut names = Vec::new();
    let mut at = 0;
    while at < filled.len() {
        let next = word(at)?;
        let length = word(at.checked_add(8).ok_or_else(malformed)?)?;
        let start = at.checked_add(12).ok_or_else(malformed)?;
        let end = start.checked_add(length).ok_or_else(malformed)?;
        let name = filled
            .get(start..end)
            .ok_or_else(malformed)?
            .chunks_exact(2)
            .filter_map(|unit| unit.try_into().ok().map(u16::from_ne_bytes))
            .collect::<Vec<u16>>();
        names.push(OsString::from_wide(&name));
        if next == 0 {
            break;
        }
        at = at.checked_add(next).ok_or_else(malformed)?;
    }
    Ok(names)
}

/// The error for a directory listing not laid out as documented.
fn malformed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "a directory listing is not as Windows documents it",
    )
}

/// `bytes` as the `ULONG` length a call takes.
fn byte_length(bytes: usize) -> io::Result<u32> {
    u32::try_from(bytes).map_err(|_| malformed())
}

/// `name` in UTF-16, if it is one plain component: not empty, `.` or
/// `..`, and holding no `/`, `\`, `:` (which would name an alternate data
/// stream) or NUL.
fn plain_name(name: &OsStr) -> io::Result<Vec<u16>> {
    let wide: Vec<u16> = name.encode_wide().collect();
    let separator = |unit: &u16| matches!(*unit, 0 | 0x2F | 0x5C | 0x3A);
    if wide.is_empty() || name == "." || name == ".." || wide.iter().any(separator) {
        return Err(refusal::not_a_single_name(name));
    }
    Ok(wide)
}

/// Mark the file or empty directory `handle` opened (with the right to
/// delete it) to be deleted when its last handle closes, which is when
/// `handle` drops: `FileDispositionInformation`.
fn mark_for_deletion(handle: &OwnedHandle) -> io::Result<()> {
    // `FILE_DISPOSITION_INFORMATION`: one `BOOLEAN`, `DeleteFile`.
    let delete: u8 = 1;
    let mut status = nt::IoStatusBlock::default();
    // SAFETY: `handle` is live and was opened with `DELETE` access, and
    // `delete` is readable for the one byte given. `status` is writable.
    let result = unsafe {
        nt::set_information_file(
            handle.as_raw_handle(),
            &mut status,
            (&delete as *const u8).cast(),
            1,
            nt::FILE_DISPOSITION_INFORMATION,
        )
    };
    checked(result)
}

/// Rename what `handle` opened (with the right to delete it) to `name`,
/// UTF-16, in the directory `to_dir`, replacing a file already there:
/// `FileRenameInformation` with `to_dir` as its root directory.
fn rename_to(handle: &OwnedHandle, to_dir: &Dir, name: &[u16]) -> io::Result<()> {
    let name_bytes = name
        .len()
        .checked_mul(2)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a file name is too long"))?;
    // `FILE_RENAME_INFORMATION` on 64-bit Windows: `ReplaceIfExists` (a
    // `BOOLEAN`) at 0, `RootDirectory` at 8, `FileNameLength` in bytes at
    // 16, and `FileName` from 20.
    let mut bytes = Vec::with_capacity(20usize.saturating_add(name_bytes as usize));
    bytes.push(1);
    bytes.extend_from_slice(&[0u8; 7]);
    bytes.extend_from_slice(&(to_dir.handle.as_raw_handle() as usize).to_ne_bytes());
    bytes.extend_from_slice(&name_bytes.to_ne_bytes());
    for unit in name {
        bytes.extend_from_slice(&unit.to_ne_bytes());
    }
    // The system checks the length against the size of the whole
    // structure, which holds one name unit and is padded to a multiple of
    // 8 (24 bytes), so a one-character name is shorter than it. Pad to
    // that size, whatever the name's length.
    let padded = bytes.len().max(24).div_ceil(8).saturating_mul(8);
    bytes.resize(padded, 0);
    // `u64`s, so the structure is aligned as the system expects.
    let words: Vec<u64> = bytes
        .chunks(8)
        .map(|chunk| {
            let mut word = [0u8; 8];
            for (slot, byte) in word.iter_mut().zip(chunk) {
                *slot = *byte;
            }
            u64::from_ne_bytes(word)
        })
        .collect();
    let length = byte_length(bytes.len())?;
    let mut status = nt::IoStatusBlock::default();
    // SAFETY: `handle` is live and was opened with `DELETE` access, which
    // renaming needs. `words` holds the structure, readable for `length`
    // bytes, which is the whole of `bytes`. `status` is writable. The
    // root directory in the structure is the handle of a live `Dir`,
    // borrowed for the call.
    let result = unsafe {
        nt::set_information_file(
            handle.as_raw_handle(),
            &mut status,
            words.as_ptr().cast(),
            length,
            nt::FILE_RENAME_INFORMATION,
        )
    };
    checked(result)
}

/// `handle`, opened by walking `names` and described by `info`, as a
/// file, if it is a regular file with only that one name. A file with
/// another hard link may be one outside the directory the walk began in,
/// which a link planted beneath it would otherwise expose, so it is
/// refused. The check is on the open handle, so the file cannot be
/// swapped after it.
fn lone_file<N: AsRef<OsStr>>(handle: OwnedHandle, info: Info, names: &[N]) -> io::Result<File> {
    if info.is_dir() {
        return Err(refusal::not_a_file(names));
    }
    if info.links > 1 {
        return Err(refusal::hard_linked(names));
    }
    Ok(File::from(handle))
}
