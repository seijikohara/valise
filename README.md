<div align="center">

<img src="docs/images/icon.png" alt="Icon of Valise" width="112">

# Valise

**Valise shows the content of an archive before you extract it, and creates archives for other computers**

[![CI](https://github.com/seijikohara/valise/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/seijikohara/valise/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/seijikohara/valise?label=release)](https://github.com/seijikohara/valise/releases/latest)
[![macOS 14 or later](https://img.shields.io/badge/macOS-14_or_later-blue)](#install)
[![License](https://img.shields.io/github/license/seijikohara/valise)](LICENSE)

[Install](#install) | [First steps](#first-steps) | [Performance](#performance) | [Limits](#limits) | [User guide](docs/guide.md) | [Contribute](CONTRIBUTING.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/content-dark.png">
  <img src="docs/images/content-light.png" alt="The window of the archive “Trip to Kyoto.zip”. A colored band shows the sizes of the items by type. Below the band, a list shows the files, and the details show a preview and the properties of the selected picture.">
</picture>

</div>

Valise is an app that opens, extracts, creates, and changes archives on Macs with Apple silicon.

- **Content before the extraction:** Valise shows the list of the files, the sizes, and a preview of pictures and text. You can then extract only the files that you need.
- **Sizes of the items:** A colored band shows how much space each item takes, and the type of its content.
- **Correct names:** Some archives do not declare the encoding of the names. Valise shows the names of your archive in each encoding, and you select the correct line.
- **Protection of your files:** Valise refuses paths and links that lead out of the target folder. Valise never replaces a file without a question.
- **Protection of your disk:** Valise asks before the extraction of content that is much larger than the archive.
- **Changes inside an archive:** Add, rename, and remove files in ZIP, 7z, and tar archives. Valise writes all changes at once, and moves the old archive to the Trash.
- **Archives for other computers:** Valise leaves out the metadata of the Mac, and warns you about names that do not work on Windows.
- **Archives for a Mac:** On request, a created archive keeps the Finder tags and the other attributes of your files.
- **Passwords and parts:** Create encrypted ZIP and 7z archives, and split an archive into parts.
- **Formats:** Valise reads ZIP, 7z, RAR, tar, LZH, CAB, ISO, and [more formats](docs/guide.md#formats). Valise creates ZIP, 7z, tar.gz, tar.xz, and tar.zst.
- **No network access:** Valise contains no account, no telemetry, and no search for updates.

A valise is a small travel bag. The band in the window shows the space that each item takes.

## Install

| Requirement | Value |
| --- | --- |
| Mac | Apple silicon. Valise does not support an Intel processor. |
| macOS | 14 or later. Development and tests use macOS 26, and earlier versions are untested. |

### Install with Homebrew

1. Run the command:

   ```sh
   brew install --cask seijikohara/tap/valise
   ```

2. [Approve the app](#approve-the-app).

| Task | Command |
| --- | --- |
| Update the app | `brew upgrade --cask valise` |
| Remove the app | `brew uninstall --cask valise` |
| Remove the app and your settings | `brew uninstall --zap --cask valise` |
| Install the nightly build | `brew install --cask seijikohara/tap/valise@nightly` |
| Update the nightly build | `brew upgrade --cask valise@nightly` |

- **Release:** The cask contains a new release within one day.
- **Nightly build:** The build contains the latest commit of the `develop` branch. `brew upgrade` skips the build unless you name the cask, because the build has no version.
- **One cask:** You can install only one of the two casks at the same time.
- **Default app:** If Valise opens your archives by default, turn off the switches in the settings, in the section **File types**, before you remove the app.

### Install without Homebrew

1. Download a build:

   | Build | Content | Download |
   | --- | --- | --- |
   | Release | The latest release, from the `main` branch | [`Valise-arm64.zip`](https://github.com/seijikohara/valise/releases/latest/download/Valise-arm64.zip) |
   | Nightly | The latest commit of the `develop` branch | [`Valise-nightly-arm64.zip`](https://github.com/seijikohara/valise/releases/download/nightly/Valise-nightly-arm64.zip) |

2. Open the archive.
3. Move **Valise** to the **Applications** folder.
4. [Approve the app](#approve-the-app).

> [!NOTE]
> Valise does not update itself. To update the app, repeat the steps.

### Approve the app

macOS blocks the first start of Valise, because Apple has not notarized the app.

- **Reason:** The notarization needs a paid Apple Developer account, which the project does not have.
- **Repetition:** macOS asks again after each update, because macOS cannot recognize two builds as the same app.

> [!IMPORTANT]
> Approve the app only if you trust the repository.

1. Open **Valise**. macOS shows a warning.
2. In the warning, select **Done**, not **Move to Trash**.
3. Open **System Settings** > **Privacy & Security**.
4. Under **Security**, select **Open Anyway** next to the message about Valise. The button disappears about one hour after step 1.
5. Enter your login password.

Apple describes the steps in [Safely open apps on your Mac](https://support.apple.com/en-us/102445).

### Verify the download

GitHub signs a record of the origin of each build.
Before you open the archive, run the command to make sure that the repository produced your download:

```sh
gh attestation verify Valise-arm64.zip --repo seijikohara/valise
```

- **Nightly build:** Use the name of the nightly archive, `Valise-nightly-arm64.zip`.
- **Error:** If the command reports an error, delete the archive, and download the archive again.

## First steps

| Goal | Action |
| --- | --- |
| See the content of an archive | Drop the archive on the first window, or press <kbd>⌘O</kbd>. |
| See a file before the extraction | Select the file, and look at the details on the right. |
| Extract some files | Select the files, and click **Extract … items**. |
| Extract everything | Press <kbd>⌘E</kbd> while nothing is selected. |
| Extract to another folder | Press <kbd>⇧⌘E</kbd>, and select the folder. |
| Correct unreadable names | Click **Names: …**, and select the line with the correct names. |
| Add files to an archive | Press <kbd>⇧⌘A</kbd>, select the files, and press <kbd>⌘S</kbd>. |
| Rename or remove an item in an archive | Hold <kbd>Control</kbd>, click the item, and select the command. Then press <kbd>⌘S</kbd>. |
| Create an archive | Drop files on the first window, or press <kbd>⌘N</kbd>. |
| Open archives with Valise by default | Press <kbd>⌘,</kbd>, and select **File types**. |
| Find a command or a recent archive | Press <kbd>⌘K</kbd>. |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/encoding-dark.png">
  <img src="docs/images/encoding-light.png" alt="The question “Which names are correct?” with three names of the archive in each of ten encodings. The line Japanese (Shift_JIS) is selected and shows readable names.">
</picture>

The [user guide](docs/guide.md) explains all functions, all settings, and all keyboard shortcuts.

## Privacy

Valise opens no network connection itself.

- **Links:** The command **Valise on GitHub** and the buttons **Website** and **License** open the repository of Valise in your browser.
- **Passwords:** Valise never saves a password. Valise forgets the password of an archive when you close the window.
- **Recent archives:** Valise stores the paths of up to 20 archives on your Mac. The file `~/Library/Preferences/io.github.seijikohara.valise.plist` contains the paths and the settings.
- **Running operations:** During an operation, `~/Library/Application Support/Valise` contains the path of the temporary folder. After a crash, Valise uses the path to move the replaced items back.

The user guide lists [everything that Valise stores](docs/guide.md#what-valise-stores).

## Performance

| Measurement | Value |
| --- | --- |
| Memory with an open archive | 26 MB |
| CPU time in 10 min without use | 0.01 s |
| Size of the app | 29 MB |

<details>
<summary>Conditions of the measurement</summary>

- **Build:** A release build on December 31, 2026
- **Mac:** Apple M2 Pro with 32 GB of memory and macOS 26.7.5
- **Memory:** The physical footprint that the command `footprint` reports
- **Archive:** A ZIP archive with 1,000 files
- **Display:** The display slept during the measurement.

</details>

## Limits

### Formats and passwords

- **RAR:** Valise cannot create RAR archives. Valise also cannot open a RAR archive with a password, so extract the archive with the program that created it.
- **ZIP with strong encryption:** Valise cannot extract a ZIP archive with the strong encryption of PKZIP. Extract the archive with the program that created it.
- **Encrypted ZIP archives from Valise:** The Finder and the Windows Explorer cannot open the archives, because Valise encrypts with AES-256. The recipient needs an app such as Valise or 7-Zip.
- **Hidden names:** Only a 7z archive can hide the names of its files. An encrypted ZIP archive shows the names of the files and the targets of the links.
- **Split archives:** Valise joins only parts with the [names in the user guide](docs/guide.md#split-archives). Examples of other sets are CAB files and RAR parts that start with an `.exe` file.
- **Number of items:** Valise opens an archive with up to 5,000,000 items and up to 250 MB of names, because the list stays in memory.

### Changes inside an archive

- **Formats:** Valise changes only ZIP, 7z, tar, tar.gz, tar.xz, and tar.zst. For another format, extract the files, and create an archive.
- **Split and damaged archives:** Valise does not change a split archive or a damaged archive. Extract the files, and create an archive.

### Previews

- **Types:** A preview shows text and pictures in the formats PNG, JPEG, GIF, WebP, and SVG. A GIF shows only its first picture.
- **Size:** Valise reads up to 8 MiB of a file for a preview, and shows up to 1 MiB of text.

### Mac

- **Symbolic links:** Valise does not keep or restore the Finder tags and the other attributes of a symbolic link.
- **Access control lists:** Valise ignores the lists in a downloaded archive, because a list can give access to other users.
- **Volumes without a Trash:** Some volumes, such as network volumes, have no Trash. Valise asks before the deletion of a replaced item, and then starts the operation again.
- **Functions without a test by hand:** Only automated tests cover the drag to the Finder, the services, and the change of the default apps.
- **Languages:** The app is available only in English.

## Prior art

| Project | Idea |
| --- | --- |
| [The Unarchiver](https://theunarchiver.com) | One app that opens many formats and detects the encoding of the names |

Valise is an independent project and contains no code from the listed product.

## License

- **Valise:** [MIT license](LICENSE)
- **Dependencies:** The app contains the licenses in `Contents/Resources/ThirdPartyLicenses.txt`.
