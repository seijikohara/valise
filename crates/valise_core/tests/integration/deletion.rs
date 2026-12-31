//! Deletes existing folders on a volume without a trash.

use std::{
    fs::{self, File, Permissions},
    os::unix::fs::{PermissionsExt as _, symlink},
    path::PathBuf,
};

use tempfile::TempDir;
use valise_core::{
    Archive, ConflictPolicy, Control, Error, ExistingItem, ExtractOptions, Extraction, Selection,
    Trash, TrashError,
};

use crate::common::{directory, file, folder, no_trash, not_replaced, open, tar, tree, write};

/// A folder "d" with items deep inside, and an archive with another folder "d".
struct DeepFolder {
    folder: TempDir,
    archive: Archive,
}

impl DeepFolder {
    fn new() -> Self {
        let folder = folder();
        let path = folder.path().join("archive.tar");
        write(&path, tar(&[directory("d/"), file("d/new", b"new")]));
        let deep = Self {
            archive: open(&path),
            folder,
        };
        write(&deep.item("sub/memo.txt"), "memo");
        write(&deep.item("sub/deep/old.txt"), "old");
        symlink("memo.txt", deep.item("sub/link")).unwrap();
        deep
    }

    fn out(&self) -> PathBuf {
        self.folder.path().join("out")
    }

    /// Returns the path of an item inside the existing folder.
    fn item(&self, path: &str) -> PathBuf {
        self.out().join("d").join(path)
    }

    fn replace(
        &self,
        trash: Trash,
        may_delete: &[ExistingItem],
        control: &Control,
    ) -> Result<Extraction, Error> {
        let options = ExtractOptions {
            conflict: ConflictPolicy::Replace,
            trash: Some(trash),
            may_delete: may_delete.to_vec(),
            ..ExtractOptions::default()
        };
        self.archive
            .extract(&Selection::All, &self.out(), &options, control)
    }

    /// Returns the items that the user has to permit.
    fn ask(&self, may_delete: &[ExistingItem]) -> Vec<ExistingItem> {
        let result = self.replace(no_trash(), may_delete, &Control::default());
        not_replaced(result.unwrap_err())
    }

    /// Changes the folder after the permission. The next extraction has to keep the folder,
    /// and to ask again.
    fn check_change(change: impl FnOnce(&Self)) {
        let deep = Self::new();
        let known = deep.ask(&[]);
        change(&deep);
        let changed = tree(&deep.out());
        let items = deep.ask(&known);
        assert_ne!(items, known);
        assert_eq!(tree(&deep.out()), changed);
        // The second answer concerns the new state.
        deep.replace(no_trash(), &items, &Control::default())
            .unwrap();
        assert_eq!(tree(&deep.out()), ["d/", "d/new=new"]);
    }
}

#[test]
fn an_unchanged_folder_needs_one_permission() {
    let deep = DeepFolder::new();
    let known = deep.ask(&[]);
    // The first extraction moved the folder away and back.
    assert_eq!(deep.ask(&[]), known);
    deep.replace(no_trash(), &known, &Control::default())
        .unwrap();
    assert_eq!(tree(&deep.out()), ["d/", "d/new=new"]);
}

#[test]
fn a_changed_file_deep_inside_a_folder_needs_a_new_permission() {
    DeepFolder::check_change(|deep| write(&deep.item("sub/memo.txt"), "longer memo"));
    // Neither the size nor the time of the content shows the change.
    DeepFolder::check_change(|deep| {
        let path = deep.item("sub/memo.txt");
        let modified = path.metadata().unwrap().modified().unwrap();
        write(&path, "MEMO");
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
    });
}

#[test]
fn a_new_file_deep_inside_a_folder_needs_a_new_permission() {
    DeepFolder::check_change(|deep| write(&deep.item("sub/deep/added.txt"), "added"));
}

#[test]
fn a_removed_file_deep_inside_a_folder_needs_a_new_permission() {
    DeepFolder::check_change(|deep| fs::remove_file(deep.item("sub/deep/old.txt")).unwrap());
}

#[test]
fn a_new_name_deep_inside_a_folder_needs_a_new_permission() {
    DeepFolder::check_change(|deep| {
        let new = deep.item("sub/deep/other.txt");
        fs::rename(deep.item("sub/deep/old.txt"), new).unwrap();
    });
}

#[test]
fn new_access_rights_deep_inside_a_folder_need_a_new_permission() {
    DeepFolder::check_change(|deep| {
        let mode = Permissions::from_mode(0o600);
        fs::set_permissions(deep.item("sub/memo.txt"), mode).unwrap();
    });
}

#[test]
fn a_change_at_the_end_of_an_extraction_needs_a_new_permission() {
    let deep = DeepFolder::new();
    let known = deep.ask(&[]);
    // The extraction already moved the folder away. A program with an open file can still
    // write.
    let trash = Trash::new(|item| {
        write(&item.join("sub/memo.txt"), "late memo");
        Err(TrashError::Missing("The volume has no trash.".to_owned()))
    });
    let result = deep.replace(trash, &known, &Control::default());
    assert_ne!(not_replaced(result.unwrap_err()), known);
    assert_eq!(fs::read(deep.item("sub/memo.txt")).unwrap(), b"late memo");
}

#[test]
fn a_folder_with_an_unreadable_part_stays() {
    let deep = DeepFolder::new();
    let known = deep.ask(&[]);
    let before = tree(&deep.out());
    let set_mode = |mode| {
        fs::set_permissions(deep.item("sub/deep"), Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o000);
    let results =
        [&[], known.as_slice()].map(|known| deep.replace(no_trash(), known, &Control::default()));
    set_mode(0o755);
    for result in results {
        let error = result.unwrap_err();
        assert!(
            matches!(&error, Error::NotExamined { item, path, .. }
                if *item == deep.out().join("d") && *path == deep.item("sub/deep")),
            "{error}"
        );
    }
    assert_eq!(tree(&deep.out()), before);
}

#[test]
fn a_cancellation_ends_the_check_of_a_folder() {
    let deep = DeepFolder::new();
    let known = deep.ask(&[]);
    let before = tree(&deep.out());
    let control = Control::default();
    let trash = {
        let control = control.clone();
        Trash::new(move |_| {
            control.cancel();
            Err(TrashError::Missing("The volume has no trash.".to_owned()))
        })
    };
    let error = deep.replace(trash, &known, &control).unwrap_err();
    assert!(matches!(error, Error::Canceled), "{error}");
    assert_eq!(tree(&deep.out()), before);
}
