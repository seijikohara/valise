# Use Valise

The guide is for people who installed Valise. For the installation, read the [README](../README.md#install).

- [Open an archive](#open-an-archive)
- [Look at the content](#look-at-the-content)
- [Extract files](#extract-files)
- [What Valise does not extract](#what-valise-does-not-extract)
- [Correct unreadable names](#correct-unreadable-names)
- [Open an archive with a password](#open-an-archive-with-a-password)
- [Test an archive](#test-an-archive)
- [Change an archive](#change-an-archive)
- [Create an archive](#create-an-archive)
- [Formats](#formats)
- [Use Valise from the Finder](#use-valise-from-the-finder)
- [Change the settings](#change-the-settings)
- [What Valise stores](#what-valise-stores)
- [Solve a problem](#solve-a-problem)
- [Keyboard shortcuts](#keyboard-shortcuts)

## Open an archive

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/start-dark.png">
  <img src="images/start-light.png" alt="The first window with the buttons Open and Compress. Below the buttons, the list Recent shows three archives and their folders.">
</picture>

| Action | Effect |
| --- | --- |
| Drop archives on the first window or on the window of an archive. | Each archive opens in its own window. |
| Press <kbd>⌘O</kbd>, or click **Open…**. | You select the archives in a dialog. |
| Click an archive below **Recent**. | The archive opens again. The list shows the latest 4 archives that still exist. |
| Press <kbd>⌘K</kbd>, and enter a part of the name. | The list shows up to 20 recent archives. |
| Double-click an archive in the Finder. | The archive opens if Valise is the [default app](#file-types) for the type. |

- **Other files:** If you drop other files, or archives together with other files, the window **New archive** opens.
- **Type of the file:** **Open…** accepts every file, because Valise recognizes an archive by its content.
- **One window for each archive:** An archive has only one window. If you open the archive again, the window comes to the front.

To remove an archive from the list **Recent**, click the button **×** at the end of its line. The archive itself stays on the disk.

### Close a window or quit Valise

Valise quits after you close the last window. In the following situations, Valise asks first:

| Situation | Button | Effect |
| --- | --- | --- |
| You close a window during an operation. | **Stop and close** | The operation ends, and Valise removes the unfinished files. |
| You quit Valise or log out during an operation. | **Stop and quit** | All operations end, and Valise removes the unfinished files. |
| You close a window with unsaved [changes of an archive](#change-an-archive). | **Discard and close** | The archive stays without the changes. |
| You quit Valise or log out with unsaved changes. | **Discard and quit** | All archives stay without the changes. |

- **Logout:** macOS cancels the logout because of the question. Log out again after Valise has quit.
- **Changes during the question:** If you change an archive in another window during the question, Valise asks again after your answer.

## Look at the content

The top of the window shows the format, the number of files, and the sizes. Below the top, the window has three parts: the band, the list, and the details.

### The band

The band shows how much space each item takes. Each segment is one file or folder, and the color shows the type of most of its content:

- **Photos and media**
- **Documents**
- **Programs**
- **Data**
- **Other**

| Goal | Action |
| --- | --- |
| See the name and the size of a segment | Move the pointer over the segment. |
| Select the items of a segment in the list | Click the segment. |

- **Small items:** Small items of the same type share one segment, such as **3 more**.
- **One folder:** If one folder contains the whole content, the band shows the items in the folder.
- **Missing sizes:** The band is absent if the archive does not contain the sizes of its files.

### The list

| Goal | Action |
| --- | --- |
| Open or close a folder | Double-click the folder, or press <kbd>→</kbd> or <kbd>←</kbd>. |
| Sort the list | Click the title of a column. A second click reverses the order. |
| Select more than one item | Hold <kbd>⌘</kbd> or <kbd>⇧</kbd>, and click. |
| Find a file | Press <kbd>⌘F</kbd>, and enter a part of the name. |
| Go to the first result of a search | Press <kbd>Return</kbd>. |
| Read a changed archive again | Press <kbd>⌘R</kbd>. |

- **Search:** The search looks only at the names, not at the content of the files. The results form a flat list with the folder of each file.
- **Lock:** A lock marks an encrypted file.
- **Red triangle:** A red triangle marks an item that Valise does not extract. Move the pointer over the triangle to read [the reason](#what-valise-does-not-extract).
- **Hidden columns:** A narrow window hides some columns. To see the columns, make the window wider.

### Metadata of the Mac

Many archives from a Mac contain files that only the Finder needs, such as `.DS_Store` and `__MACOSX`. Valise hides the files.

To show or hide the files, press <kbd>⇧⌘.</kbd>. Valise remembers your choice, and the choice also changes the extraction:

| State | Extraction |
| --- | --- |
| Hidden | Valise [restores the Finder tags and the other attributes](#what-the-extracted-files-keep) that the files contain. |
| Visible | Valise writes the files with the metadata next to your files. |

Valise extracts an ordinary file with a name such as `._a.txt` in both states, because the content of the file decides:

- **ZIP and tar:** The list shows the ordinary file, unless the file is encrypted.
- **Other formats and encrypted files:** The list hides the file until you show the metadata. After the extraction, a message shows the number of hidden ordinary files.
- **Selected items:** If you extract only some items, Valise leaves out the hidden files next to the items. If you select `a.txt`, and the hidden file `._a.txt` is an ordinary file, a message shows the number of omitted files.
- **exFAT and FAT:** Valise [refuses the file](#what-valise-does-not-extract) in two cases. The file `a.txt` exists in the same folder, or the archive has the download mark.

### The details and the preview

The details on the right describe the selected item. If nothing is selected, the details describe the archive.

To hide or show the details, press <kbd>⌥⌘P</kbd>. For one selected file, the details also show a preview:

| Content | Preview |
| --- | --- |
| Pictures: PNG, JPEG, GIF, WebP, SVG | The picture and its size in pixels. A GIF shows only its first picture. |
| Text and source files | Up to 1 MiB of the text |
| All other files | **This type of file has no preview** |

- **Size:** Valise reads up to 8 MiB for a preview. A larger picture has no preview.
- **SVG files:** An SVG file that refers to other files appears as text. The drawing therefore cannot read your files.
- **Compressed tar archives:** The preview of a file at the end of the archive can take as long as the reading of the whole archive.

## Extract files

| Goal | Action |
| --- | --- |
| Extract everything | Click **Extract** while nothing is selected. |
| Extract some items | Select the items, and click **Extract … items**. |
| Select the folder first | Click **Extract to…**, or press <kbd>⇧⌘E</kbd>. |
| Extract to a folder of the Finder | Drag the items from the list to the Finder. |

- **Target folder:** **Extract** uses the folder of the archive. You can select [another folder](#extraction) in the settings.
- **Folder for the content:** If you extract everything, and the archive has more than one item at its top, Valise creates a folder with the name of the archive.
- **Selected items:** Selected items go directly to the target folder.
- **Error or stop:** If an error occurs, or if you click **Stop**, no unfinished file stays in the target folder. Valise writes the files to a hidden folder first, and moves the files at the end.
- **Result:** At the end, a message shows the number of files. To see the files, click **Show in Finder**.

### If an item already exists

Valise never replaces an item without a question:

| Button | Effect |
| --- | --- |
| **Keep both** | The extracted item gets a number, such as `a 2.txt`. |
| **Replace** | The existing item moves to the Trash after the extraction of all items. |
| **Skip** | The existing item stays, and Valise does not extract the other one. |

- **Folders:** **Replace** moves an existing folder with its whole content to the Trash. Valise does not combine two folders.
- **More than one item:** If you replace more than one item, the Trash receives the items in a folder with the name `Replaced items`.
- **Protection of the archive:** Valise never replaces the archive itself or a folder that contains the archive. Extract the archive again, and select **Keep both**.

Some volumes, such as network volumes, have no Trash. Valise then asks one more question, which shows the number of existing items:

| Button | Effect |
| --- | --- |
| **Cancel** | The existing items stay, and Valise extracts nothing. |
| **Delete and replace** | Valise extracts the archive again, and deletes the existing items permanently at the end. |

- **Changed items:** If another program changes an existing item before the deletion, Valise asks again. In a folder, Valise checks all items, also their permissions and attributes.
- **Unreadable folders:** If Valise cannot read a part of an existing folder, Valise does not delete the folder. All existing items stay, and a message shows the reason.
- **Missing files:** If a file disappears while Valise checks an existing folder, Valise checks the folder a second time. If a file disappears again, all existing items stay, and a message asks you to try again.
- **Other errors:** An item can also stay outside the Trash for another reason, such as missing permissions. All existing items then stay, and a message shows the reason.

### If two items in the archive have the same name

Two different names in an archive can look equal on your Mac:

- Valise uses the wrong encoding for the names. To repair the names, [select another encoding](#correct-unreadable-names).
- Only the case of the letters is different, such as in `a.txt` and `A.txt`.
- The names use two different forms of Unicode for the same characters.

The extraction depends on the names:

- **Equal names:** Valise extracts all items, and adds a number to the later ones.
- **Same path twice:** The later item is a newer version of the earlier one. Valise extracts only the later item.

### If the content is much larger than the archive

A small archive can contain data that fills your disk. Two limits protect the disk:

| Limit | Condition | Effect |
| --- | --- | --- |
| Size of the content | The content is larger than 1 GiB, and more than 300 times as large as the archive. | Valise asks before the extraction. |
| Free space | The free space would fall below 256 MiB. On a disk with less than 25 GiB, the limit is 1% of the disk. | Valise stops the extraction. |

> [!CAUTION]
> Select **Extract anyway** only if you trust the archive.

### What the extracted files keep

| Property | Result |
| --- | --- |
| Time of the last change | Valise restores the time. |
| Permissions | Valise restores the permissions, but you can always read and write your files. Other users never get write access. |
| Download mark of macOS (quarantine) | Each file gets the mark of the archive, so macOS checks extracted apps. |
| Finder tags and other extended attributes | Valise restores the attributes while the [metadata of the Mac](#metadata-of-the-mac) is hidden. A symbolic link gets no attributes. |
| Access control lists | Valise restores the lists together with the extended attributes. The exceptions are a downloaded archive and a drag to the Finder. |
| Files such as `.DS_Store` | Valise leaves out the files while the metadata of the Mac is hidden. |
| Hard links | Valise restores the links. On a volume without hard links, such as exFAT, each name gets its own copy of the file. |
| Copies of a file in a RAR archive | Each copy is an independent file with its own time and its own permissions. |
| Owner | The extracted files belong to you. |

- **Downloaded archives:** Valise ignores the access control lists of an archive with the download mark, because a list can give access to other users.
- **Missing metadata:** If an item does not get its metadata, for example because the metadata is damaged, a message shows the number of affected items.

## What Valise does not extract

Valise refuses an item in three cases, extracts all others, and lists the refused items at the end:

- **Dangerous items:** The path or the link of the item leads to another place on your Mac.
- **Impossible items:** macOS or the volume of the target folder cannot store the item.
- **Unreadable items:** Valise cannot read a file with a name such as `._a.txt`, and cannot decide whether the file is an ordinary file.

| Message | Reason |
| --- | --- |
| **The path starts at the root of the disk** | The file would go to a fixed place, such as `/etc` or `C:\`, instead of your folder. |
| **The path leads out of the folder** | The path contains `..`. |
| **The name is invalid** | The name is empty, contains a zero byte, or the disk does not accept the name. |
| **The name or the link is too long** | macOS allows 255 characters in a name, and 1,023 bytes in a path or in the target of a link. |
| **The item is inside a file or a link** | A link in the path could lead to another folder. |
| **The link leads out of the folder** | Through the link, a program could later read or change a file outside the folder. |
| **The archive does not contain the target of the link** | The item is a second name for a file that the archive does not contain. |
| **The item is a device** | Devices, pipes, and sockets are not files, and an archive does not need them. |
| **Valise cannot read the item** | The content of a file with a name such as `._a.txt` is damaged, or uses an unsupported compression. |
| **The volume reserves the name for the attributes of another file** | A volume with exFAT or FAT keeps the attributes of `a.txt`, such as the download mark, in the file `._a.txt`. |

If the volume reserves a name, select a folder on a volume with APFS or Mac OS Extended. Then extract the archive again.

If you extract only some items, Valise can also refuse a link to an item that you did not select. Extract the target together with the link.

## Correct unreadable names

Older archives often contain names without their encoding. A wrong encoding turns the names into meaningless characters.

Valise compares all names of the archive, and selects the most probable encoding. If the names are still wrong:

1. Click **Names: …** at the top of the window. A list shows three names of your archive in each encoding.
2. Click the line with the correct names. The list and all extracted files use the selected encoding.

You can also compare the encodings with the keyboard:

- **Selection:** Press <kbd>Tab</kbd>, and then <kbd>↓</kbd> or <kbd>↑</kbd>. The list of the archive shows the names in the selected encoding, and the question stays open.
- **End:** Press <kbd>Esc</kbd> to close the question.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/encoding-dark.png">
  <img src="images/encoding-light.png" alt="The question “Which names are correct?” with three names of the archive in each of ten encodings. Lines with invalid characters are gray.">
</picture>

- **Gray lines:** A gray line contains characters that are impossible in the encoding.
- **Missing button:** The button is absent if the archive declares its encoding, or if all names contain only basic Latin characters.
- **Unsaved changes:** You cannot select an encoding while the archive has unsaved [changes](#change-an-archive).

Valise offers the following encodings:

| Language | Names of the encodings in Valise |
| --- | --- |
| All languages | **Unicode (UTF-8)** |
| Japanese | **Japanese (Shift_JIS)**, **Japanese (EUC-JP)** |
| Chinese | **Simplified Chinese (GB 18030)**, **Traditional Chinese (Big5)** |
| Korean | **Korean (EUC-KR)** |
| Western European languages | **Latin (MS-DOS, CP437)**, **Western European (MS-DOS, CP850)**, **Western European (Windows-1252)**, **Western European (Mac OS Roman)** |

## Open an archive with a password

| Encrypted part | What you see | Action |
| --- | --- | --- |
| Only the content | The list of the files. Valise asks for the password before Valise extracts, tests, or shows an encrypted file. | Enter the password, and click **Unlock**. |
| The names and the content | **The names in this archive are encrypted** | Enter the password, and click **Open**. |

- **Storage:** Valise never saves the password, and forgets the password when you close the window.
- **Drag to the Finder:** To drag encrypted files, enter the password first. Then drag the files again.
- **RAR:** Valise opens RAR archives with a password, except [some old RAR archives](#old-rar-archives).
- **Strong encryption:** Valise cannot extract a ZIP archive with the strong encryption of PKZIP. Extract the archive with the program that created it.

## Test an archive

A test reads each file of the archive, and writes nothing. If the format has a checksum, Valise compares the file with the checksum.

1. Open the archive.
2. Press <kbd>⌘T</kbd>.

| Result | Meaning |
| --- | --- |
| **The archive has no errors** | All files are intact. |
| A list of the damaged files | You cannot repair a damaged file. Get another copy of the archive. |
| A list of the files that Valise cannot test | Valise does not support the compression of the files. |

In a ZIP archive with damaged files, you can still select and extract the undamaged files.

## Change an archive

You can add, rename, and remove files and folders in an archive. Valise collects the changes at the bottom of the window.

> [!NOTE]
> The archive stays the same until you save the changes. Until then, the extraction and the preview use the saved content.

| Goal | Action |
| --- | --- |
| Add files or folders | Press <kbd>⇧⌘A</kbd>, and select the files. |
| Rename an item | Select the item, and press <kbd>F2</kbd>. |
| Remove items | Select the items, and press <kbd>⌘Delete</kbd>. |
| Take back the changes of some items | Select the items, and press <kbd>⌥⌘Delete</kbd>. |
| Take back the addition of a file | Click the cross next to the name at the bottom of the window. |
| Take back all changes | Click **Discard**. |
| Write the archive with all changes | Click **Save changes**, or press <kbd>⌘S</kbd>. |

The menu **Archive** also contains the commands. To see only the commands for an item, hold <kbd>Control</kbd>, and click the item.

### Add files

- **Target folder:** If you select one folder, the files go into the folder. If you select one file, the files go next to the file. Otherwise, the files go to the top of the archive.
- **Existing names:** If the folder contains the name of an added file, Valise asks. **Keep both** adds a number to the added file, and **Replace** removes the existing item.
- **Existing folders:** **Replace** removes an existing folder with its whole content, because Valise does not combine two folders. The question shows the number of items in the folder.
- **Excluded files:** The options for [excluded files](#compression) in the settings apply to the content of an added folder. The options do not apply to the file or the folder that you add.
- **Unreadable files:** Valise leaves out the content of an added folder that you have no permission to read. If you cannot read the added file or folder itself, Valise shows the reason, and does not change the archive.
- **List of the omitted items:** The bottom of the window shows how many items stay outside. To see the names and the reasons, click **Show the items**.
- **Compression:** Valise compresses added files with the **Compression** of the [settings](#compression).
- **Password:** Added files get the password of the archive. Valise asks for the password before Valise saves an encrypted archive.
- **Metadata of the Mac:** Added files keep their Finder tags and other attributes only if the archive already contains metadata of the Mac.

### Rename and remove items

- **Characters:** A name cannot contain `/` or `\`, and has at most 255 characters.
- **Uppercase and lowercase letters:** Two items in a folder cannot have names that differ only in the case of the letters.
- **Metadata of the Mac:** The metadata of an existing item follows the changed name or the removal. A file with a name such as `._a.txt` and other content does not change.
- **Hidden items:** A ZIP archive can contain several items with the same path. The list shows only the latest item, and a saved change drops the others. Valise shows the number of hidden items, and asks before the save.

### How Valise saves the changes

1. Valise writes a separate file in a hidden folder next to the archive.
2. Valise compares the list of items with the expected list.
3. Valise compares the copied data with the old archive, and tests all other data.
4. The old archive moves to the Trash, and the separate file takes its place.

- **Error or stop:** If an error occurs, or if you click **Stop**, the old archive stays, and the window keeps your changes.
- **Volume without a Trash:** Valise asks before Valise deletes the old archive permanently.
- **Free space:** The disk needs space for both archives.
- **Unreadable items:** In a ZIP or 7z archive, an item stays unchanged if the item is damaged or has an unsupported compression. You can change the other items.
- **Attributes of the archive file:** The changed archive gets the Finder tags, the permissions, the access control list, and the creation date of the old archive.
- **Signed packages:** A change breaks the signature of a signed package, such as an `.apk` file.

The format decides what happens to the data of the other items:

| Format | Data of the other items |
| --- | --- |
| ZIP | The data stays compressed as before. |
| 7z | The data stays compressed as before. The exception is a group of items that 7z compressed together with a removed item. |
| tar | The data stays as before, with all attributes such as the owner. |
| tar.gz, tar.xz, and tar.zst | The data stays as before, with all attributes such as the owner. Valise compresses the whole archive again. |

After a removal from a 7z group, Valise compresses the remaining items of the group again with LZMA2. Valise uses LZMA2 also if the archive uses another method.

### Archives that Valise cannot change

Valise shows a reason instead of a change for the following archives:

- A split archive
- A damaged archive
- An archive with a format that Valise only reads, such as RAR
- A tar archive with bzip2, LZ4, LZMA, lzip, or compress

Extract the files, and [create an archive](#create-an-archive) instead.

## Create an archive

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/compress-dark.png">
  <img src="images/compress-light.png" alt="The window New archive with a list of four items. Below the list, the window contains the name, the folder, the format, the compression, the password, the parts, the metadata, and the excluded files. A warning says that three names do not work on Windows.">
</picture>

1. Press <kbd>⌘N</kbd>, and select files and folders. You can also drop files and folders on the first window.
2. Change the name, the folder, and the options.
3. Click **Compress**.
4. To see the archive in the Finder, click **Show in Finder**.

To add more items, click **Add…**, or drop the items on the window **New archive**.

If an archive with the same name exists, Valise asks before the replacement:

- **Order:** The existing archive moves to the Trash with all its parts after the other archive is complete. If an error occurs, the existing archive stays in its folder.
- **Volume without a Trash:** Valise asks before Valise deletes the existing archive permanently. **Delete and replace** starts the compression again.
- **Selected archives:** Valise never replaces an archive that you selected, or that is in a selected folder. Select another name or another folder.

### Select the format

| Format | Use the format if |
| --- | --- |
| **ZIP** | You do not know the computer of the recipient. |
| **7z** | You want a smaller archive than ZIP, and the recipient has an app for 7z. |
| **tar.gz** | The recipient uses a Mac or Linux. |
| **tar.xz** | The recipient uses a Mac or Linux, and you want a small archive. |
| **tar.zst** | You want a short compression time, and the recipient has an app for Zstandard. |

**Compression** offers **Fast**, **Normal**, and **Small**. A smaller archive takes more time.

### Protect the archive with a password

Only ZIP and 7z can have a password. Both formats use AES-256.

1. Select **Protect the content with a password**.
2. Enter the password two times.
3. For 7z, select **Hide the names of the files too** if the names are confidential.

> [!WARNING]
> Keep the password in a safe place. Valise does not save the password, and nobody can open the archive without it.

- **App of the recipient:** The Finder and the Windows Explorer cannot open an encrypted ZIP archive. The recipient needs an app such as Valise or 7-Zip.
- **Visible names:** Everybody can read the names of the files and the targets of the links in an encrypted ZIP archive.

### Split the archive

To send a large archive in smaller files, select a size next to **Parts**. To enter a size in megabytes, select **Other**.

- **Names:** The parts have names such as `Archive.zip.001` and `Archive.zip.002`.
- **App of the recipient:** The recipient needs all parts in the same folder, and an app that joins the parts, such as Valise or 7-Zip.
- **One part:** If the whole archive fits into one part, Valise creates a normal file.

### Leave out unnecessary files

| Option | Default | Valise leaves out |
| --- | --- | --- |
| **Files that macOS adds, such as .DS_Store** | On | `.DS_Store`, files that start with `._`, `__MACOSX`, `.Spotlight-V100`, `.Trashes`, `.fseventsd` |
| **Developer folders, such as .git, node_modules, and target** | Off | `.git`, `.hg`, `.svn`, `node_modules`, `target`, `.venv`, `__pycache__`, `.gradle`, `.next`, `DerivedData` |

- **Own folders:** The second option compares only the names. The option also leaves out your own folder with the name `target`.
- **Number of the items:** The bottom of the window shows how many items stay outside.
- **Symbolic links:** A symbolic link stays a link.

### Keep the metadata of the Mac

To include Finder tags, other extended attributes, and access control lists, select **Keep Mac metadata**. The option is off for each archive that you create.

| Format | Place of the metadata |
| --- | --- |
| ZIP and 7z | The folder `__MACOSX` |
| tar.gz, tar.xz, and tar.zst | A file next to each item, such as `._a.txt` for `a.txt` |

- **On a Mac:** Valise restores the metadata of all formats. The program `ditto` restores the metadata from ZIP, and the program `tar` restores the metadata from tar.gz and tar.xz.
- **On other computers:** The metadata appears as additional files. Leave the option off if the recipient does not use a Mac.
- **Symbolic links:** The archive does not contain the metadata of symbolic links.

### Check the names for Windows

If some names do not work on Windows, a warning appears. To see the reasons, click **Show the names**:

| Message | Reason |
| --- | --- |
| **Windows does not allow “…” in a name** | The name contains one of the characters `< > : " \| ? * \`, or an invisible character. |
| **Windows removes the dot or the space at the end** | The name changes on Windows. |
| **Windows uses the name for a device** | The name is reserved, such as `CON`, `NUL`, or `COM1`. |
| **Windows regards the name as equal to “…”** | Two names differ only in uppercase and lowercase letters. |
| **The path is too long for many programs** | The path in the archive has more than 200 characters. |

You can create the archive without a change. If the recipient uses Windows, rename the files first.

## Formats

Valise recognizes an archive by its content. The extension matters only for the Finder and for a drop on a window.

| Format | Extensions | Read | Create | Password |
| --- | --- | --- | --- | --- |
| ZIP | `.zip` | Yes | Yes | Read: AES and ZipCrypto. Create: AES-256. |
| Files that use ZIP | `.zipx`, `.jar`, `.war`, `.ear`, `.apk`, `.ipa`, `.xpi`, `.cbz`, `.epub` | Yes | No | Same as ZIP |
| 7z | `.7z`, `.cb7` | Yes | `.7z` | AES-256, also for the names |
| RAR 4 and RAR 5 | `.rar`, `.cbr` | Yes | No | Read: AES-128 in RAR 4 and AES-256 in RAR 5, also for the names |
| tar | `.tar` | Yes | No | None |
| tar with gzip | `.tar.gz`, `.tgz` | Yes | `.tar.gz` | None |
| tar with xz | `.tar.xz`, `.txz` | Yes | `.tar.xz` | None |
| tar with Zstandard | `.tar.zst`, `.tzst` | Yes | `.tar.zst` | None |
| tar with bzip2 | `.tar.bz2`, `.tbz`, `.tbz2` | Yes | No | None |
| tar with LZ4, LZMA, lzip, or compress | `.tar.lz4`, `.tar.lzma`, `.tlz`, `.tar.lz`, `.tar.Z` | Yes | No | None |
| One compressed file | `.gz`, `.bz2`, `.xz`, `.zst`, `.lz4`, `.lzma`, `.lz`, `.Z` | Yes | No | None |
| LHA | `.lzh`, `.lha` | Yes | No | No |
| CAB | `.cab` | Yes | No | No |
| ISO 9660 disk image | `.iso` | Yes | No | None |
| XAR and installer packages | `.xar`, `.pkg` | Yes | No | No |
| cpio and ar | `.cpio`, `.ar`, `.a` | Yes | No | None |
| Linux packages | `.deb`, `.rpm` | Yes | No | No |

- **Methods in ZIP archives:** Valise reads Deflate, Deflate64, bzip2, LZMA, xz, Zstandard, and PPMd.
- **Packages:** The packages `.pkg` and `.deb` contain more archives, such as `Payload` and `data.tar.gz`. Extract the inner archive, and open the inner archive in Valise.

### Old RAR archives

Valise cannot open the following archives. Extract the archives with the program that created them.

- **Solid archives of RAR 4:** In a solid archive, RAR compresses all files together. Valise opens solid archives of RAR 5.
- **Encrypted archives of RAR 2 and earlier versions:** The versions use other ciphers than AES.

### Split archives

Open any part of a split archive. Valise finds the other parts if all parts are in the same folder.

| Names of the parts | Read | Create |
| --- | --- | --- |
| `a.zip.001`, `a.zip.002`, and the same scheme for all other formats | Yes | Yes |
| `a.z01`, `a.z02`, `a.zip` | Yes | No |
| `a.part1.rar`, `a.part2.rar` | Yes | No |
| `a.rar`, `a.r00`, `a.r01` | Yes | No |

- **Number of parts:** An archive can have up to 9,999 parts.
- **Other schemes:** Valise does not join other schemes, such as a set of CAB files or RAR parts that start with an `.exe` file.

## Use Valise from the Finder

The Finder offers two services of Valise:

1. Select files in the Finder.
2. Hold <kbd>Control</kbd>, and click one of the files.
3. Select **Services**, and then one of the commands:

   | Command | Effect |
   | --- | --- |
   | **Extract with Valise** | A small window extracts the archives without showing their content. |
   | **Compress with Valise** | The window **New archive** opens with the selected files. |

If a command is absent, turn on the command in the System Settings. Select **Keyboard** > **Keyboard Shortcuts…** > **Services**.

The small window shows one line for each archive:

- **Questions:** The window asks if an archive needs a password, or if an item already exists.
- **End:** The window closes itself if no problem occurs. Otherwise, the window shows **The extraction has ended** with the results until you click **Close**.
- **Double-click:** The small window can also extract each archive that you double-click. Select **Extract at once** in the [settings](#extraction).

## Change the settings

To open the settings, press <kbd>⌘,</kbd>. To close the settings, press <kbd>Esc</kbd>.

- **Changes:** Each change applies at once.
- **Pages:** The settings have four pages. To find a setting on any page, enter a part of its name in the search field.

### Extraction

| Setting | Default | Options |
| --- | --- | --- |
| **Archives from the Finder** | **Show the content** | **Show the content** opens a window with the list. **Extract at once** extracts the archive in a small window. |
| **Extract to** | **Same folder** | **Same folder** uses the folder of the archive. **Ask each time** lets you select a folder. **One folder** always uses the folder that you select with **Change…**. |
| **Move the archive to the Trash** | Off | Moves the archive with all its parts to the Trash after the extraction |
| **Show the new items in the Finder** | Off | Opens the Finder after the extraction |

Valise moves an archive to the Trash only after the extraction of the whole archive. The archive stays in the following situations:

- You skipped an item.
- Valise refused an item.
- The archive is damaged.
- The archive has unsaved [changes](#change-an-archive), because Valise needs the archive for the save.
- The archive changed during the extraction. A message shows the reason.
- The archive cannot move to the Trash. A message shows the reason.

### Compression

Each archive that you create starts with the following options. You can change the options for one archive in the window **New archive**.

| Setting | Default |
| --- | --- |
| **Format** | **ZIP** |
| **Compression** | **Normal** |
| **Leave out the files of macOS** | On |
| **Leave out developer folders** | Off |

### File types

The page shows which app opens each type of archive. Before you change the list, move Valise to the **Applications** folder.

| Goal | Action |
| --- | --- |
| Open one type with Valise | Turn on the switch of the type. |
| Open all types with Valise | Click **Use Valise for all types**. |
| Use the earlier app again | Turn off the switch. |

- **Confirmation:** macOS can ask you to confirm each change.
- **Only one app:** If no other app can open a type, you cannot turn off its switch.

### Appearance

**Text size** is 100% by default, and applies to all windows. **−** and **+** select one of nine sizes from 75% to 137%, and **Reset** selects 100%.

The keys <kbd>⌘+</kbd>, <kbd>⌘−</kbd>, and <kbd>⌘0</kbd> also change the text size.

## What Valise stores

| Place | Content | Time |
| --- | --- | --- |
| `~/Library/Preferences/io.github.seijikohara.valise.plist` | The settings, the paths of up to 20 recent archives, and the size of the window. The file also contains the earlier default app for each type that Valise took over. | Always |
| A hidden folder in the target folder. The name starts with `.valise-`. | The unfinished files, and the items that Valise replaces | During an extraction, a compression, or a save of changes |
| A small file in `~/Library/Application Support/Valise` | The path of the hidden folder | During an extraction, a compression, or a save of changes |
| `io.github.seijikohara.valise.lock` in the temporary folder of your account (`$TMPDIR`) | The process ID of the running app. Valise locks the file, and therefore runs only once. | Always |

- **Never on the disk:** Valise never stores a password or the content of an archive.
- **No transfer:** Valise sends nothing to anyone. The [README](../README.md#privacy) describes the links that open your browser.

If Valise or the Mac ends unexpectedly during an operation, the hidden folder and the small file can remain. The hidden folder can contain items that Valise was about to replace.

At its next start, Valise restores the items:

1. Valise moves the items back to the target folder. If the target folder already contains an item with the same name, the returned item gets a number.
2. Valise removes the hidden folder.
3. Valise shows a list of the returned items.

## Solve a problem

| Problem or message | Solution |
| --- | --- |
| **“…” is not an archive that Valise can read** | Compare the file with the table of the [formats](#formats). If the download is incomplete, download the file again. |
| **“…” is missing. Put all parts of the archive into the same folder, and try again** | Copy the missing part next to the other parts. Do not rename the parts. |
| **The password is wrong. Enter another password** | Check uppercase and lowercase letters, and enter the password again. |
| **… is damaged: …. Get a new copy of the archive** | Download or copy the archive again. In a ZIP archive, you can still extract the undamaged files. |
| **… is damaged: …, or the file has another password. Get a new copy of the archive** | If the file has another password, close the window. Then open the archive again, and enter the password of the file. Otherwise, download or copy the archive again. |
| **Valise cannot open an archive that RAR 2 or an earlier version encrypted. …** | Read [which RAR archives Valise cannot open](#old-rar-archives). |
| **Valise cannot read this archive: RAR solid archive support unavailable.** | Read [which RAR archives Valise cannot open](#old-rar-archives). |
| **Valise does not support the encryption of this archive. Extract it with the program that created it** | Use the original program, or ask the sender for a ZIP or 7z archive. |
| **“…” changed. Open the archive again** | Another program changed the file. Press <kbd>⌘R</kbd>. |
| **The disk has too little free space. …** | Delete some files, or click **Extract to…** and select a folder on another disk. |
| **The content is much larger than the archive** | Read [why Valise asks](#if-the-content-is-much-larger-than-the-archive). |
| **… items were not extracted** | Read the reasons in the list, and [the meaning of each reason](#what-valise-does-not-extract). |
| **The archive accepts no changes** | Read [which archives Valise cannot change](#archives-that-valise-cannot-change). |
| **The changes are not saved** | Read the reason in the message, correct the cause, and click **Save changes** again. The archive is unchanged. |
| **The names keep their encoding** | Save or discard the changes, and select the encoding again. |
| **There is nothing to compress. All files are missing or excluded** | Turn off the options next to **Leave out**, or add other files. |
| **the archive needs too many parts. Select a larger part size** | Select a larger size next to **Parts**. |
| The names of the files are not readable. | [Select the correct names](#correct-unreadable-names). |
| A picture has no preview. | Extract the file. Valise shows only [some formats](#the-details-and-the-preview), up to 8 MiB. |
| **The app for … is the same. …** | macOS did not change the default app. Try again, and confirm the question of macOS. |
| The Finder still opens another app. | Turn on the switch for the extension on the page [File types](#file-types). |

If the table does not contain your problem, [report the problem](https://github.com/seijikohara/valise/issues). Do not attach an archive with private files.

## Keyboard shortcuts

### All windows

| Action | Shortcut |
| --- | --- |
| Open an archive | <kbd>⌘O</kbd> |
| Create an archive | <kbd>⌘N</kbd> |
| Extract the selected items, or everything | <kbd>⌘E</kbd> |
| Extract to another folder | <kbd>⇧⌘E</kbd> |
| Test the archive | <kbd>⌘T</kbd> |
| Add files to the archive | <kbd>⇧⌘A</kbd> |
| Save the changes of the archive | <kbd>⌘S</kbd> |
| Read the archive again | <kbd>⌘R</kbd> |
| Show the archive in the Finder | <kbd>⌥⌘R</kbd> |
| Find a file | <kbd>⌘F</kbd> |
| Show or hide the details | <kbd>⌥⌘P</kbd> |
| Show or hide the metadata of the Mac | <kbd>⇧⌘.</kbd> |
| Make the text larger or smaller | <kbd>⌘+</kbd>, <kbd>⌘−</kbd> |
| Use the original text size | <kbd>⌘0</kbd> |
| Find a command or a recent archive | <kbd>⌘K</kbd> |
| Open the settings | <kbd>⌘,</kbd> |
| Close the window | <kbd>⌘W</kbd> |
| Minimize the window | <kbd>⌘M</kbd> |
| Hide Valise, or hide the other apps | <kbd>⌘H</kbd>, <kbd>⌥⌘H</kbd> |
| Quit Valise | <kbd>⌘Q</kbd> |

### The list of an archive

| Action | Shortcut |
| --- | --- |
| Select the next or the previous item | <kbd>↓</kbd>, <kbd>↑</kbd> |
| Add the next or the previous item to the selection | <kbd>⇧↓</kbd>, <kbd>⇧↑</kbd> |
| Select the first or the last item | <kbd>Home</kbd> or <kbd>⌘↑</kbd>, <kbd>End</kbd> or <kbd>⌘↓</kbd> |
| Open a folder, or go to the next item | <kbd>→</kbd> |
| Close a folder, or go to its parent folder | <kbd>←</kbd> |
| Select all items, or nothing | <kbd>⌘A</kbd>, <kbd>Esc</kbd> |
| Extract the selected items, or everything | <kbd>Return</kbd> |
| Rename the selected item | <kbd>F2</kbd> |
| Remove the selected items from the archive | <kbd>⌘Delete</kbd> |
| Take back the changes of the selected items | <kbd>⌥⌘Delete</kbd> |
