//! Whether the console will be able to read the destination drive.
use std::path::Path;

/// File system name and whether the drive is removable. Only known on Windows.
#[cfg(windows)]
fn describe(path: &Path) -> Option<(String, bool)> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumePathNameW(path: *const u16, root: *mut u16, length: u32) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(
            root: *const u16, name: *mut u16, name_length: u32, serial: *mut u32, component: *mut u32,
            flags: *mut u32, system: *mut u16, system_length: u32,
        ) -> i32;
    }
    const REMOVABLE: u32 = 2;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut root, mut system) = ([0u16; 512], [0u16; 64]);
    // SAFETY: every buffer outlives the call and is passed with its length.
    unsafe {
        if GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) == 0 {
            return None;
        }
        let none = std::ptr::null_mut();
        if GetVolumeInformationW(root.as_ptr(), none, 0, none.cast(), none.cast(), none.cast(), system.as_mut_ptr(), system.len() as u32) == 0 {
            return None;
        }
        let end = system.iter().position(|unit| *unit == 0).unwrap_or(system.len());
        Some((String::from_utf16_lossy(&system[..end]), GetDriveTypeW(root.as_ptr()) == REMOVABLE))
    }
}

#[cfg(not(windows))]
fn describe(_: &Path) -> Option<(String, bool)> {
    None
}

/// A warning if this is a USB drive the console cannot read.
pub fn problem(path: &Path) -> Option<String> {
    let existing = path.ancestors().find(|ancestor| ancestor.exists())?;
    unreadable(&describe(&existing.canonicalize().ok()?)?)
}

fn unreadable((system, removable): &(String, bool)) -> Option<String> {
    (*removable && system != "FAT32").then(|| {
        format!(
            "This USB drive is formatted as {system}, but the console can only read FAT32. \
             Formatting erases a drive, so copy anything you need off it first."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usb_drives_need_to_be_fat32() {
        assert!(unreadable(&("exFAT".into(), true)).unwrap().contains("exFAT"));
        assert!(unreadable(&("NTFS".into(), true)).is_some());
        assert_eq!(unreadable(&("FAT32".into(), true)), None);
        assert_eq!(unreadable(&("NTFS".into(), false)), None);
        // Must not fail on real paths, whatever drive the tests run from.
        let _ = problem(&std::env::temp_dir().join("not-there-yet"));
    }
}
