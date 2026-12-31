# Valise user guide

This guide is for people who installed Valise.
For the installation, read the [README](../README.md#install).

- [Open an archive](#open-an-archive)
- [Look at the content](#look-at-the-content)
- [Extract files](#extract-files)
- [What Valise does not extract](#what-valise-does-not-extract)
- [Correct garbled names](#correct-garbled-names)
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
  <img src="images/start-light.png" alt="The first window with the buttons Open and Compress, and the list of the recent archives">
</picture>

Use one of these ways:

| Way | Effect |
| --- | --- |
| Drop archives on a window of Valise | Each archive opens in its own window |
| Press <kbd>⌘O</kbd>, or click **Open…** | You select the archives in a dialog |
| Click an archive below **Recent** | The archive opens again |
| Press <kbd>⌘K</kbd>, and enter a part of the name | The list shows up to 20 recent archives |
| Double-click an archive in the Finder | The archive opens if Valise is the [default app](#file-types) for its type |

If you drop other files, or archives together with other files, the window **New archive** opens instead.
**Open…** accepts every file, because Valise recognizes an archive by its content.

To remove an archive from the list **Recent**, move the pointer over it, and click **Remove from the list**.
The archive itself stays on the disk.

Valise quits after you close the last window.
If you close a window during an operation, Valise asks first. **Stop and close** ends the operation and removes the unfinished files.
Valise also asks if you quit it during an operation, or if you log out. macOS then cancels the logout, so log out again after Valise has quit.
Unsaved [changes of an archive](#change-an-archive) lead to the same questions.
If you change an archive in another window during the question, Valise asks again after your answer.

## Look at the content

The top of the window shows the format, the number of files, and the sizes.
The rest of the window has three parts: the band, the list, and the details.

### The band

The band **The items by size** shows how much space each item takes.
Each segment is one file or folder. The color shows the type of most of its content:

- **Photos and media**
- **Documents**
- **Programs**
- **Data**
- **Other**

Small items of the same type share one segment, such as **3 more**.
To see the name and the size of a segment, move the pointer over it.
To select the items in the list, click the segment.

If the archive does not contain the sizes of its files, the band is absent.

### The list

| Goal | Action |
| --- | --- |
| Open or close a folder | Double-click it, or press <kbd>→</kbd> or <kbd>←</kbd> |
| Sort the list | Click the title of a column. A second click reverses the order. |
| Select more than one item | Hold <kbd>⌘</kbd> or <kbd>⇧</kbd>, and click |
| Find a file | Press <kbd>⌘F</kbd>, and enter a part of its name |
| Read a changed archive again | Press <kbd>⌘R</kbd> |

The search looks only at the names, not at the content of the files.
The results form a flat list with the folder of each file. Press <kbd>Return</kbd> to go to the first result.

A lock marks an encrypted file.
A red mark shows an item that Valise does not extract. Move the pointer over the mark to read [the reason](#what-valise-does-not-extract).

A narrow window hides some columns. Make the window wider to see them.

### Metadata of the Mac

Many archives from a Mac contain files that only the Finder needs, such as `.DS_Store` and `__MACOSX`.
Valise hides them. To see them, press <kbd>⇧⌘.</kbd>. Valise remembers your choice.

While the files are visible, an extraction writes them next to your files.
While they are hidden, an extraction [restores the Finder tags and other attributes](#what-the-extracted-files-keep) that they contain.

### The details and the preview

The details on the right describe the selected item, or the archive if nothing is selected.
To hide or show them, press <kbd>⌥⌘P</kbd>.

If you select one file, the details also show a preview:

| Content | Preview |
| --- | --- |
| Pictures: PNG, JPEG, GIF, WebP, SVG | The picture and its size in pixels. A GIF shows only its first picture. |
| Text and source files | Up to 1 MiB of the text |
| All other files | **This type of file has no preview** |

Valise reads up to 8 MiB for a preview. A larger picture has no preview.
An SVG file that refers to other files appears as text, so a drawing cannot read your files.
In a compressed tar archive, the preview of a late file can take as long as reading the whole archive.

## Extract files

| Goal | Action |
| --- | --- |
| Extract everything | Click **Extract** while nothing is selected |
| Extract some items | Select them, and click **Extract … items** |
| Select the folder first | Click **Extract to…**, or press <kbd>⇧⌘E</kbd> |
| Extract to a folder of the Finder | Drag the items from the list to the Finder |

**Extract** uses the folder of the archive. You can select [another folder](#general) in the settings.

If you extract everything and the archive has more than one item at its top, Valise creates a folder with the name of the archive.
Selected items go directly to the target folder.

Valise first writes the files to a hidden folder, and moves them to their place at the end.
If you click **Stop**, or if an error occurs, no unfinished file stays in the target folder.

At the end, a message shows the number of files. Click **Show in Finder** to see them.

### If an item already exists

Valise never replaces an item without a question:

| Button | Effect |
| --- | --- |
| **Keep both** | The new item gets a number, such as `a 2.txt` |
| **Replace** | The existing item moves to the Trash after the extraction of all new items |
| **Skip** | The existing item stays, and Valise does not extract the new one |

**Replace** also moves an existing folder with its whole content to the Trash. It does not combine two folders.
If you replace more than one item, the Trash receives them in a folder with the name `Replaced items`.

Some volumes, such as network volumes, have no Trash. Valise then asks one more question, which shows the number of existing items:

| Button | Effect |
| --- | --- |
| **Cancel** | The existing items stay, and Valise extracts nothing |
| **Delete and replace** | Valise extracts the archive again, and deletes the existing items permanently at the end |

If another program changes an existing item before its deletion, Valise asks again.
If an item cannot move to the Trash for another reason, for example without the necessary permissions, all existing items stay, and a message shows the reason.

Valise never replaces the archive itself, or a folder that contains the archive. Extract the archive again, and select **Keep both** in this case.

### If two items in the archive have the same name

Two different names in an archive can look equal on your Mac:

- Valise uses the wrong encoding for the names. [Correct the names](#correct-garbled-names) in this case.
- Only the case of the letters is different, such as in `a.txt` and `A.txt`.
- The names use two different forms of Unicode for the same characters.

Valise extracts all of these items, and adds a number to the later ones.
If the archive contains the same path twice, the later item is a new version. Valise extracts only this version.

### If the content is very large

A small archive can contain data that fills your disk.
Valise asks before it extracts more than 1 GiB that is also more than 300 times as large as the archive.
Select **Extract anyway** only if you trust the archive.

Valise also stops before the free space of the disk falls below 256 MiB.
On a disk with less than 25 GiB, 1% of the disk stays free.

### What the extracted files keep

| Property | Result |
| --- | --- |
| Time of the last change | Valise restores it |
| Permissions | Valise restores them, but you can always read and write your files. Other users never get write access. |
| Download mark of macOS (quarantine) | Each file gets the mark of the archive, so macOS checks extracted apps as usual |
| Finder tags and other extended attributes | Valise restores them while the [metadata of the Mac](#metadata-of-the-mac) is hidden. A symbolic link gets none. |
| Access control lists | Valise restores them together with the extended attributes, except in two cases: a downloaded archive, and a drag to the Finder |
| Files such as `.DS_Store` | Valise leaves them out while the metadata of the Mac is hidden |
| Hard links | Valise restores them. On a volume without hard links, such as exFAT, each name gets its own copy of the file. |
| Owner | The new files belong to you |

An access control list can give access to other users, so Valise ignores the lists of an archive with the download mark.
If an item does not get its metadata, for example because the metadata is damaged, a message shows the number of these items.

## What Valise does not extract

An archive can contain paths that write to other places on your Mac.
Valise refuses these items, extracts all others, and lists the refused ones at the end:

| Message | Reason |
| --- | --- |
| **The path starts at the root of the disk** | The file would go to a fixed place, such as `/etc` or `C:\`, instead of your folder |
| **The path leads out of the folder** | The path contains `..` |
| **The name is invalid** | The name is empty, contains a zero byte, or the disk does not accept it |
| **The name or the link is too long** | macOS allows 255 characters in a name, and 1,023 bytes in a path or in the target of a link |
| **The item is inside a file or a link** | A link in the path could lead to another folder |
| **The link leads out of the folder** | A program could later read or change a file outside of the folder through this link |
| **The archive does not contain the target of the link** | The item is a second name for a file that the archive does not contain |
| **The item is a device** | Devices, pipes, and sockets are not files, and an archive does not need them |

If you extract only some items, a link to an item that you did not select can also be refused.
Extract the target together with the link.

## Correct garbled names

Older archives often contain names without their encoding. A wrong guess turns them into meaningless characters.
Valise compares all names of the archive, and selects the most probable encoding.

If the names are still wrong:

1. Click **Names** at the top of the window. A list shows three names of your archive in each encoding.
2. Select the line with the correct names. The list and all extracted files use this encoding.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/encoding-dark.png">
  <img src="images/encoding-light.png" alt="The question “Which names are correct?” with ten encodings. Lines with invalid characters are gray.">
</picture>

Gray lines contain characters that are impossible in the encoding.
The button **Names** is absent if the archive declares its encoding, or if all names contain only basic Latin characters.

Valise offers these encodings:

- Unicode (UTF-8)
- Japanese (Shift_JIS) and Japanese (EUC-JP)
- Simplified Chinese (GB 18030) and Traditional Chinese (Big5)
- Korean (EUC-KR)
- Latin (MS-DOS, CP437)
- Western European (MS-DOS, CP850), Western European (Windows-1252), and Western European (Mac OS Roman)

## Open an archive with a password

If only the content is encrypted, the list of the files is visible.
Valise asks for the password before it extracts, tests, or shows an encrypted file. Enter it, and click **Unlock**.

If the names are encrypted too, the window shows **The names in this archive are encrypted**.
Enter the password, and click **Open**.

Valise never saves the password, and forgets it when you close the window.

To drag encrypted files to the Finder, enter the password first. Then drag the files again.

Valise cannot open RAR archives with a password, and ZIP archives with the strong encryption of PKZIP.

## Test an archive

A test reads each file of the archive, and compares it with its checksum if the format has one. It writes nothing.

1. Open the archive.
2. Press <kbd>⌘T</kbd>. Valise shows **The archive has no errors**, a list of the damaged files, or a list of the files with an unsupported compression.

You cannot repair a damaged file. Get a new copy of the archive.
In a ZIP archive, you can still select and extract the undamaged files.

## Change an archive

You can add, rename, and remove files and folders in an archive.
Valise collects the changes at the bottom of the window. The archive stays the same until you click **Save changes**.

| Goal | Action |
| --- | --- |
| Add files or folders | Press <kbd>⇧⌘A</kbd>, and select the files |
| Rename an item | Select the item, and press <kbd>F2</kbd> |
| Remove items | Select the items, and press <kbd>⌘Delete</kbd> |
| Take back the changes of some items | Select the items, and press <kbd>⌥⌘Delete</kbd> |
| Take back the addition of a file | Click the cross next to its name at the bottom of the window |
| Take back all changes | Click **Discard** |
| Write the archive with all changes | Click **Save changes**, or press <kbd>⌘S</kbd> |

The menu **Archive** and the menu of an item, which opens with <kbd>Control</kbd> and a click, contain the same commands.

- **Folder for added files:** If you select one folder, the files go into the folder. If you select one file, the files go next to it. Otherwise, the files go to the top of the archive.
- **Existing names:** If the folder contains the name of an added file, Valise asks. **Keep both** adds a number to the added file, and **Replace** removes the existing item.
- **Existing folders:** **Replace** removes an existing folder with its whole content, because Valise does not combine two folders. The question shows the number of items in the folder.
- **Names:** A name cannot contain `/` or `\`. Two items in a folder cannot have names that differ only in the case of the letters.
- **Files that stay outside:** The options for [excluded files](#compress) in the settings apply to the content of an added folder. They do not apply to the file or the folder that you add.
- **Unreadable files:** Valise leaves out the content of an added folder that you have no permission to read. If you cannot read the added file or folder itself, Valise does not change the archive, and shows the reason.
- **List of the omitted items:** The bottom of the window shows how many items stay outside. Click **Show the items** to see their names and the reasons.
- **Extraction and preview:** Both use the saved content until you save the changes.

### How Valise saves the changes

1. Valise writes a separate file in a hidden folder next to the archive.
2. Valise compares the list of items with the expected list. It compares the copied data with the old archive, and tests all other data.
3. The old archive moves to the Trash, and the file takes its place.

- **Error or stop:** If an error occurs, or if you click **Stop**, the old archive stays, and the window keeps your changes.
- **Volume without a Trash:** Valise asks before it deletes the old archive permanently.
- **Free space:** The disk needs space for both archives.
- **Unreadable items:** In a ZIP or 7z archive, an item that is damaged or has an unsupported compression stays as it is. You can change the other items.
- **Attributes of the archive file:** The new file gets the Finder tags, the permissions, the access control list, and the creation date of the old archive.

| Format | Data of the other items |
| --- | --- |
| ZIP | Stays compressed as before |
| 7z | Stays compressed as before, except for items that 7z compressed together with a removed item. Valise compresses the remaining items of the group again with LZMA2, also if the archive uses another method |
| tar | Stays as before, with all attributes such as the owner |
| tar.gz, tar.xz, and tar.zst | Stays as before, with all attributes such as the owner. Valise compresses the whole archive again |

- **Password:** Added files get the password of the archive. Valise asks for the password before it saves an encrypted archive.
- **Metadata of the Mac:** Added files keep their Finder tags and other attributes only if the archive already contains metadata of the Mac. The metadata of an existing item follows its new name or its removal. A file with a name such as `._a.txt` and other content does not change.
- **Hidden items:** A ZIP archive can contain several items with the same path. The list shows only the latest one, and a change drops the others. Valise shows their number, and asks before it saves the changes.
- **Signed packages:** A change breaks the signature of a signed package, such as an `.apk` file.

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
  <img src="images/compress-light.png" alt="The window New archive with a list of four items, the choices for the format, the password, and the parts, and a warning about three names that do not work on Windows">
</picture>

1. Press <kbd>⌘N</kbd>, and select files and folders. You can also drop them on a window of Valise.
2. Change the name, the folder, and the options.
3. Click **Compress**. At the end, **Show in Finder** shows the new archive.

To add more items, click **Add…**, or drop them on the window **New archive**.
If an archive with this name exists, Valise asks before it replaces the archive.
The existing archive moves to the Trash with all its parts after the new archive is complete. If an error occurs, the existing archive stays in its folder.
On a volume without a Trash, Valise asks before it deletes the existing archive permanently. **Delete and replace** starts the compression again.
Valise never replaces an archive that you selected, or that is in a selected folder. Select another name or another folder in this case.

### Select the format

| Format | Use it if |
| --- | --- |
| **ZIP** | You do not know the computer of the recipient |
| **7z** | You want a smaller archive than ZIP, and the recipient has an app for 7z |
| **tar.gz** | The recipient uses a Mac or Linux |
| **tar.xz** | The recipient uses a Mac or Linux, and you want a small archive |
| **tar.zst** | The speed is important, and the recipient has an app for Zstandard |

**Compression** offers **Fast**, **Normal**, and **Small**. A smaller archive takes more time.

### Protect the archive with a password

Only ZIP and 7z can have a password. Both use AES-256.

1. Select **Protect the content with a password**.
2. Enter the password two times.
3. For 7z, select **Hide the names of the files too** if the names are confidential.

Keep the password in a safe place. Valise does not save it, and nobody can open the archive without it.

The Finder and the Windows Explorer cannot open an encrypted ZIP. The recipient needs an app such as Valise or 7-Zip.
Everybody can read the names of the files and the targets of the links in an encrypted ZIP.

### Split the archive

To send a large archive in smaller files, select a size next to **Parts**.
Select **Other** to enter a size in megabytes.

The parts have names such as `Archive.zip.001` and `Archive.zip.002`.
The recipient needs all parts in the same folder, and an app that joins them, such as Valise or 7-Zip.
If the whole archive fits into one part, Valise creates a normal file.

### Leave out unnecessary files

| Option | Default | Valise leaves out |
| --- | --- | --- |
| **Files that macOS adds, such as .DS_Store** | On | `.DS_Store`, files that start with `._`, `__MACOSX`, `.Spotlight-V100`, `.Trashes`, `.fseventsd` |
| **Developer folders, such as .git, node_modules, and target** | Off | `.git`, `.hg`, `.svn`, `node_modules`, `target`, `.venv`, `__pycache__`, `.gradle`, `.next`, `DerivedData` |

The second option compares only the names. It also leaves out your own folder with the name `target`.
The bottom of the window shows how many items stay outside.

A symbolic link stays a link.

### Keep the metadata of the Mac

Select **Keep Mac metadata** to include Finder tags, other extended attributes, and access control lists of files and folders. The option is off for each new archive.

| Format | Place of the metadata |
| --- | --- |
| ZIP and 7z | The folder `__MACOSX` |
| tar.gz, tar.xz, and tar.zst | A file next to each item, such as `._a.txt` for `a.txt` |

- **On a Mac:** Valise restores the metadata of all formats. The program `ditto` restores it from ZIP, and the program `tar` restores it from tar.gz and tar.xz.
- **On other computers:** The metadata appears as additional files. Leave the option off if the recipient does not use a Mac.
- **Symbolic links:** The archive does not contain their metadata.

### Check the names for Windows

If some names do not work on Windows, a warning appears. Click **Show the names** to see the reasons:

| Message | Reason |
| --- | --- |
| **Windows does not allow “…” in a name** | The name contains one of the characters `< > : " \| ? * \`, or an invisible character |
| **Windows removes the dot or the space at the end** | The name changes on Windows |
| **Windows uses the name for a device** | The name is reserved, such as `CON`, `NUL`, or `COM1` |
| **Windows regards the name as equal to “…”** | Two names differ only in uppercase and lowercase letters |
| **The path is too long for many programs** | The path in the archive has more than 200 characters |

You can create the archive without a change. If the recipient uses Windows, rename the files first.

## Formats

Valise recognizes an archive by its content. The extension is only important for the Finder and for a drop on a window.

| Format | Extensions | Read | Create | Password |
| --- | --- | --- | --- | --- |
| ZIP | `.zip` | Yes | Yes | Read: AES and ZipCrypto. Create: AES-256. |
| Files that use ZIP | `.zipx`, `.jar`, `.war`, `.ear`, `.apk`, `.ipa`, `.xpi`, `.cbz`, `.epub` | Yes | No | Same as ZIP |
| 7z | `.7z`, `.cb7` | Yes | `.7z` | AES-256, also for the names |
| RAR 4 and RAR 5 | `.rar`, `.cbr` | Yes | No | No |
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

In ZIP archives, Valise reads the methods Deflate, Deflate64, bzip2, LZMA, xz, Zstandard, and PPMd.

The packages `.pkg` and `.deb` contain more archives, such as `Payload` and `data.tar.gz`.
Extract the inner archive, and open it in Valise.

### Split archives

Open any part of a split archive. Valise finds the others if all parts are in the same folder.

| Names of the parts | Read | Create |
| --- | --- | --- |
| `a.zip.001`, `a.zip.002`, and the same scheme for all other formats | Yes | Yes |
| `a.z01`, `a.z02`, `a.zip` | Yes | No |
| `a.part1.rar`, `a.part2.rar` | Yes | No |
| `a.rar`, `a.r00`, `a.r01` | Yes | No |

An archive can have up to 9,999 parts.
Valise does not join other schemes, such as a set of CAB files or RAR parts that start with an `.exe` file.

## Use Valise from the Finder

The Finder offers two services of Valise:

1. Select files in the Finder.
2. Hold <kbd>Control</kbd>, and click one of them.
3. Select **Services**, and then one of these commands:

| Command | Effect |
| --- | --- |
| **Extract with Valise** | A small window extracts the archives without showing their content |
| **Compress with Valise** | The window **New archive** opens with the selected files |

If a command is absent, turn it on in the System Settings. Select **Keyboard** > **Keyboard Shortcuts…** > **Services**.

The small window shows one line for each archive.
It asks if an archive needs a password, or if an item already exists.
It closes itself if there is no problem. Otherwise, it shows **The extraction has ended** with the results until you click **Close**.

To extract each archive that you double-click in the same way, select **Extract at once** in the [settings](#general).

## Change the settings

Press <kbd>⌘,</kbd> to open the settings. Each change applies at once.

### General

| Setting | Default | Options |
| --- | --- | --- |
| **From the Finder** | **Show the content** | **Show the content** opens a window with the list. **Extract at once** extracts the archive in a small window. |
| **Extract to** | **Same folder** | **Same folder** uses the folder of the archive. **Ask each time** lets you select a folder. **One folder** always uses the folder that you select with **Change…**. |
| **Move the archive to the Trash** | Off | Moves the archive with all its parts to the Trash after the extraction |
| **Show the new items in the Finder** | Off | Opens the Finder after the extraction |
| **Text size** | 100% | **−** and **+** select one of nine sizes from 75% to 137%. **Reset** selects 100%. |

The text size applies to all windows. The keys <kbd>⌘+</kbd>, <kbd>⌘−</kbd>, and <kbd>⌘0</kbd> also change it.

Valise moves an archive to the Trash only if it extracted everything.
If the archive cannot move to the Trash, a message shows the reason.
The archive stays if you skipped an item, if Valise refused an item, or if the archive is damaged.
An archive with unsaved [changes](#change-an-archive) also stays, because Valise needs the archive for the save.

### Compress

Each new archive starts with these options. You can change them for one archive in the window **New archive**.

| Setting | Default |
| --- | --- |
| **Format** | **ZIP** |
| **Compression** | **Normal** |
| **Files that macOS adds, such as .DS_Store** | On |
| **Developer folders, such as .git and target** | Off |

### File types

The list shows which app opens each type of archive. Move Valise to the **Applications** folder before you change it.

| Goal | Action |
| --- | --- |
| Open one type with Valise | Turn on the switch in the column **Open with Valise** |
| Open all types with Valise | Click **Use Valise for all types** |
| Use the earlier app again | Turn the switch off |

macOS can ask you to confirm each change.
If no other app can open a type, you cannot turn its switch off.

## What Valise stores

Valise stores one file, `~/Library/Preferences/io.github.seijikohara.valise.plist`. It contains:

- The settings
- The paths of up to 20 recent archives
- The size of the window
- The earlier default app for each type that Valise took over

Valise never stores passwords, and it does not store the content of an archive.
It sends nothing to anyone. The [README](../README.md#privacy) describes the links that open your browser.

While Valise extracts files, compresses files, or saves changes, these temporary items exist:

- A hidden folder in the target folder. Its name starts with `.valise-`.
- A small file in `~/Library/Application Support/Valise`. It contains the path of the hidden folder.

If Valise or the Mac ends unexpectedly during this time, both can remain. The hidden folder can contain items that Valise was about to replace.
At its next start, Valise moves these items back to the target folder, and shows a list of them. Then it removes the hidden folder.
If the target folder already contains an item with the same name, the returned item gets a number.

## Solve a problem

| Problem or message | Solution |
| --- | --- |
| **“…” is not an archive that Valise can read** | Compare the file with the table of the [formats](#formats). If the download is incomplete, download it again. |
| **“…” is missing. Put all parts of the archive into the same folder, and try again** | Copy the missing part next to the others. Do not rename the parts. |
| **The password is wrong. Enter another password** | Check uppercase and lowercase letters, and enter the password again |
| **… is damaged: …. Get a new copy of the archive** | Download or copy the archive again. In a ZIP archive, you can still extract the undamaged files. |
| **Valise does not support the encryption of this archive. Extract it with the program that created it** | Use the original program, or ask the sender for a ZIP or 7z archive |
| **“…” changed. Open the archive again** | Another program changed the file. Press <kbd>⌘R</kbd>. |
| **The disk has too little free space. …** | Delete some files, or click **Extract to…** and select a folder on another disk |
| **The content is much larger than the archive** | Read [why Valise asks](#if-the-content-is-very-large) |
| **… items were not extracted** | Read the reasons in the list, and [what they mean](#what-valise-does-not-extract) |
| **The archive accepts no changes** | Read [which archives Valise cannot change](#archives-that-valise-cannot-change) |
| **The changes are not saved** | Read the reason in the message, correct the cause, and click **Save changes** again. The archive is unchanged. |
| **The names keep their encoding** | Save or discard the changes, and select the encoding again |
| **There is nothing to compress. All files are missing or excluded** | Turn off the options next to **Leave out**, or add other files |
| **the archive needs too many parts. Select a larger part size** | Select a larger size next to **Parts** |
| The names of the files are not readable | [Correct the names](#correct-garbled-names) |
| A picture has no preview | Extract the file. Valise shows only [some formats](#the-details-and-the-preview), up to 8 MiB. |
| **The app for … is the same. …** | macOS did not change the default app. Try again, and confirm the question of macOS. |
| The Finder still opens another app | Turn on the switch for this extension in the section [File types](#file-types) |

If your problem is not in this table, [report it](https://github.com/seijikohara/valise/issues).
Do not attach an archive with private files.

## Keyboard shortcuts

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

These shortcuts work in the list of an archive:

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
