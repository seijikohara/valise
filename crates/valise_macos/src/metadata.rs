//! The metadata of the Mac: Finder tags, other extended attributes, and access control
//! lists.
//!
//! macOS stores the metadata of an item in a file with the format AppleDouble. The
//! functions use the header `copyfile.h`.

use std::{
    ffi::{CString, OsString, c_char, c_int, c_uint, c_void},
    fs, io,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    ptr,
};

use rustix::io::Errno;

/// The attributes that macOS manages itself. An item with only these ones has nothing to
/// keep.
const SYSTEM_ATTRIBUTES: [&[u8]; 2] = [b"com.apple.provenance", QUARANTINE.as_bytes()];
/// The extended attribute with the origin of a downloaded file.
const QUARANTINE: &str = "com.apple.quarantine";
/// The first size of the buffer for the names of the attributes, in bytes.
const NAMES_LENGTH: usize = 1024;
/// The end of the name of the item that receives the metadata first.
const SCRATCH_SUFFIX: &str = ".item";

/// Writes the metadata of a file or a folder into the new file `target`. Returns false
/// if the item has no metadata. The function then creates no file.
///
/// # Errors
///
/// Returns the error of macOS.
pub fn pack_metadata(item: &Path, target: &Path) -> io::Result<bool> {
    let flags = libc::COPYFILE_ACL | libc::COPYFILE_XATTR | libc::COPYFILE_NOFOLLOW_SRC;
    let found = match copy(item, None, flags | libc::COPYFILE_CHECK) {
        Err(error) if is_unsupported(&error) => return Ok(false),
        result => result?,
    };
    if found & libc::COPYFILE_ACL == 0 && !has_attributes(item)? {
        return Ok(false);
    }
    copy(item, Some(target), flags | libc::COPYFILE_PACK)?;
    Ok(true)
}

/// Sets the extended attributes from a file of [`pack_metadata`] on an item. The
/// function never sets the quarantine attribute, and keeps an existing one. It can change
/// the time of the item. It needs write access to the folder of `source`.
///
/// Returns whether `source` also contains an access control list for
/// [`unpack_access_list`].
///
/// # Errors
///
/// Returns the error of macOS, for example if the content of `source` is invalid.
pub fn unpack_attributes(source: &Path, item: &Path) -> io::Result<bool> {
    let scratch = Scratch::new(source, item)?;
    let has_list = scratch.has_access_list()?;
    // The list can forbid the next step.
    scratch.clear_access_list()?;
    match rustix::fs::lremovexattr(&scratch.path, QUARANTINE) {
        Ok(()) | Err(Errno::NOATTR) => {}
        Err(error) => return Err(error.into()),
    }
    let flags = libc::COPYFILE_XATTR | libc::COPYFILE_NOFOLLOW;
    copy(&scratch.path, Some(item), flags)?;
    Ok(has_list)
}

/// Sets the access control list from a file of [`pack_metadata`] on an item. The list can
/// prevent later changes of the item, for example a new name. The function needs write
/// access to the folder of `source`.
///
/// # Errors
///
/// Returns the error of macOS, for example if the content of `source` is invalid.
pub fn unpack_access_list(source: &Path, item: &Path) -> io::Result<()> {
    // `copyfile` also copies the quarantine attribute, which the scratch item can have.
    let scratch = Scratch::new(source, item)?;
    let list = AccessList::of(&scratch.path)?;
    list.set(item)
}

/// Gives a file or a folder the access control list of another one. An item without a list
/// changes nothing.
///
/// # Errors
///
/// Returns the error of macOS.
pub fn copy_access_list(from: &Path, to: &Path) -> io::Result<()> {
    match AccessList::of(from) {
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && from.symlink_metadata().is_ok() =>
        {
            Ok(())
        }
        Err(error) if is_unsupported(&error) => Ok(()),
        list => list?.set(to),
    }
}

/// An access control list from the header `sys/acl.h`.
struct AccessList(*mut c_void);

/// The type of the lists of macOS.
const ACL_TYPE_EXTENDED: c_uint = 0x100;

unsafe extern "C" {
    fn acl_init(count: c_int) -> *mut c_void;
    fn acl_free(object: *mut c_void) -> c_int;
    fn acl_get_file(path: *const c_char, kind: c_uint) -> *mut c_void;
    fn acl_set_file(path: *const c_char, kind: c_uint, list: *mut c_void) -> c_int;
}

impl AccessList {
    fn empty() -> io::Result<Self> {
        // SAFETY: The function has no conditions.
        Self::check(unsafe { acl_init(0) })
    }

    /// Reads the list of an item. An item without a list is an error.
    fn of(item: &Path) -> io::Result<Self> {
        let path = text(item)?;
        // SAFETY: The path ends with a zero byte, and lives longer than the call.
        Self::check(unsafe { acl_get_file(path.as_ptr(), ACL_TYPE_EXTENDED) })
    }

    fn check(list: *mut c_void) -> io::Result<Self> {
        if list.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(list))
    }

    fn set(&self, item: &Path) -> io::Result<()> {
        let path = text(item)?;
        // SAFETY: The path ends with a zero byte, and the list is valid.
        match unsafe { acl_set_file(path.as_ptr(), ACL_TYPE_EXTENDED, self.0) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for AccessList {
    fn drop(&mut self) {
        // SAFETY: The list is valid, and no other value uses it.
        unsafe { acl_free(self.0) };
    }
}

/// An empty item with the metadata of a file. macOS can only restore all metadata at once,
/// and this includes the quarantine attribute.
struct Scratch {
    path: PathBuf,
    is_folder: bool,
}

impl Scratch {
    /// Creates the item next to `source`. It has the type of `item`.
    fn new(source: &Path, item: &Path) -> io::Result<Self> {
        let mut path = OsString::from(source);
        path.push(SCRATCH_SUFFIX);
        let path = PathBuf::from(path);
        let is_folder = item.symlink_metadata()?.is_dir();
        if is_folder {
            fs::create_dir(&path)?;
        } else {
            fs::File::create_new(&path)?;
        }
        let scratch = Self { path, is_folder };
        let flags = libc::COPYFILE_ACL | libc::COPYFILE_XATTR | libc::COPYFILE_NOFOLLOW;
        copy(source, Some(&scratch.path), flags | libc::COPYFILE_UNPACK)?;
        Ok(scratch)
    }

    fn has_access_list(&self) -> io::Result<bool> {
        let flags = libc::COPYFILE_ACL | libc::COPYFILE_CHECK;
        Ok(copy(&self.path, None, flags)? & libc::COPYFILE_ACL != 0)
    }

    fn clear_access_list(&self) -> io::Result<()> {
        AccessList::empty()?.set(&self.path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = self.clear_access_list().and_then(|()| {
            if self.is_folder {
                fs::remove_dir(&self.path)
            } else {
                fs::remove_file(&self.path)
            }
        });
        if let Err(error) = removed {
            log::warn!("{} remains: {error}", self.path.display());
        }
    }
}

/// Returns whether an item has extended attributes that belong to the user.
fn has_attributes(item: &Path) -> io::Result<bool> {
    let mut names = vec![0_u8; NAMES_LENGTH];
    let length = loop {
        match rustix::fs::llistxattr(item, &mut names[..]) {
            Err(Errno::RANGE) => names.resize(names.len() * 2, 0),
            result => break result?,
        }
    };
    let mut names = names[..length].split(|byte| *byte == 0);
    Ok(names.any(|name| !name.is_empty() && !SYSTEM_ATTRIBUTES.contains(&name)))
}

fn is_unsupported(error: &io::Error) -> bool {
    matches!(
        Errno::from_io_error(error),
        Some(Errno::NOTSUP | Errno::OPNOTSUPP)
    )
}

/// Returns a path for a function of C.
fn text(path: &Path) -> io::Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

/// Calls `copyfile`. The result is the found metadata for the flag `COPYFILE_CHECK`.
fn copy(from: &Path, to: Option<&Path>, flags: u32) -> io::Result<u32> {
    let from = text(from)?;
    let to = to.map(text).transpose()?;
    let to = to.as_ref().map_or(ptr::null(), |to| to.as_ptr());
    // SAFETY: Both paths are strings with a zero at the end, and they live longer than the
    // call. The header allows null for the target of a check, and for the state.
    let result = unsafe { libc::copyfile(from.as_ptr(), to, ptr::null_mut(), flags) };
    u32::try_from(result).map_err(|_| io::Error::last_os_error())
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use rustix::fs::{XattrFlags, getxattr, setxattr};

    use super::*;

    const TAG: &str = "com.apple.metadata:_kMDItemUserTags";

    fn set(item: &Path, name: &str, value: &str) {
        setxattr(item, name, value.as_bytes(), XattrFlags::empty()).unwrap();
    }

    fn get(item: &Path, name: &str) -> Option<String> {
        let mut value = [0; 100];
        let length = getxattr(item, name, &mut value[..]).ok()?;
        Some(String::from_utf8_lossy(&value[..length]).into_owned())
    }

    /// Runs a program, and returns its output.
    fn run(program: &str, arguments: &[&str], item: &Path) -> String {
        let output = Command::new(program)
            .args(arguments)
            .arg(item)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn only_an_item_with_metadata_needs_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let (item, target) = (folder.path().join("a"), folder.path().join("0"));
        fs::write(&item, "text").unwrap();
        assert!(!pack_metadata(&item, &target).unwrap());
        // The origin of a download is not a choice of the user.
        set(&item, QUARANTINE, "0081;1;Safari;");
        assert!(!pack_metadata(&item, &target).unwrap());
        assert!(!target.exists());
        // The names are longer than the first buffer.
        for number in 0..20 {
            set(&item, &format!("user.{number}{}", "a".repeat(100)), "1");
        }
        assert!(pack_metadata(&item, &target).unwrap());
        assert!(pack_metadata(&folder.path().join("missing"), &target).is_err());
    }

    #[test]
    fn the_metadata_returns_without_the_quarantine() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["file", "other file"] {
            fs::write(path(name), "text").unwrap();
        }
        for name in ["folder", "other folder"] {
            fs::create_dir(path(name)).unwrap();
        }
        for (from, to) in [("file", "other file"), ("folder", "other folder")] {
            let (from, to, packed) = (path(from), path(to), path("0"));
            set(&from, TAG, "Red");
            // An approval of the user, which an archive could forge.
            set(&from, QUARANTINE, "00c1;1;Safari;");
            // The list also forbids the change of the attributes.
            let list = "everyone deny delete,writeextattr";
            run("chmod", &["+a", list], &from);
            assert!(pack_metadata(&from, &packed).unwrap());
            assert!(unpack_attributes(&packed, &to).unwrap());
            assert_eq!(get(&to, TAG).as_deref(), Some("Red"));
            assert_eq!(get(&to, QUARANTINE), None);
            assert!(!run("ls", &["-lde"], &to).contains("deny"));

            set(&to, QUARANTINE, "0081;1;Safari;");
            unpack_attributes(&packed, &to).unwrap();
            assert_eq!(get(&to, QUARANTINE).as_deref(), Some("0081;1;Safari;"));

            rustix::fs::removexattr(&to, QUARANTINE).unwrap();
            unpack_access_list(&packed, &to).unwrap();
            assert_eq!(get(&to, QUARANTINE), None);
            assert_eq!(get(&to, TAG).as_deref(), Some("Red"));
            assert!(run("ls", &["-lde"], &to).contains("deny delete,writeextattr"));
            for item in [&from, &to] {
                run("chmod", &["-N"], item);
            }
            fs::remove_file(&packed).unwrap();
        }
        // No other item remains.
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 4);
        assert_eq!(fs::read(path("other file")).unwrap(), b"text");
    }

    #[test]
    fn an_access_list_moves_to_another_file() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a"), folder.path().join("b"));
        for item in [&from, &to] {
            fs::write(item, "text").unwrap();
        }
        copy_access_list(&from, &to).unwrap();
        assert!(!run("ls", &["-le"], &to).contains("deny"));
        run("chmod", &["+a", "everyone deny writeextattr"], &from);
        copy_access_list(&from, &to).unwrap();
        assert!(run("ls", &["-le"], &to).contains("deny writeextattr"));
        assert!(copy_access_list(&folder.path().join("missing"), &to).is_err());
    }

    #[test]
    fn invalid_metadata_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let (item, source) = (folder.path().join("a"), folder.path().join("0"));
        fs::write(&item, "text").unwrap();
        set(&item, "user.old", "1");
        for content in [&b""[..], b"text", b"\x00\x05\x16\x07\x00\x02\x00\x00"] {
            fs::write(&source, content).unwrap();
            assert!(unpack_attributes(&source, &item).is_err(), "{content:?}");
        }
        assert_eq!(get(&item, "user.old").as_deref(), Some("1"));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
