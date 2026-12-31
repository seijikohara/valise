<div align="center">

<img src="docs/images/icon.png" alt="" width="112">

# Valise

**See what is in an archive before you unpack it, and pack archives that open well on other computers**

[![CI](https://github.com/seijikohara/valise/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/seijikohara/valise/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/seijikohara/valise?label=release)](https://github.com/seijikohara/valise/releases/latest)
[![macOS 14 or later](https://img.shields.io/badge/macOS-14_or_later-blue)](#install)
[![License](https://img.shields.io/github/license/seijikohara/valise)](LICENSE)

[Install](#install) | [User guide](docs/guide.md) | [Contribute](CONTRIBUTING.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/content-dark.png">
  <img src="docs/images/content-light.png" alt="The archive “Trip to Kyoto.zip” with a colored band for the sizes of its items, a list of its files, and a preview of the selected picture">
</picture>

Valise opens, extracts, and creates archives on Macs with Apple silicon.
It is a native app, written in Rust. [GPUI](https://gpui.rs) draws the window on the GPU.
A valise is a small travel bag, and the band in the window shows how much space each thing in it takes.

- **Look first:** Read the list, the sizes, and a preview of pictures and text before you extract anything. Then extract only the files that you need.
- **Repair garbled names:** Some archives do not tell the encoding of their names. Valise shows the real names in each encoding, and you select the correct ones.
- **Pack for the recipient:** Valise leaves out the metadata of the Mac, or keeps Finder tags and other attributes if you want. It also warns you about names that do not work on Windows.
- **Extract safely:** Valise refuses paths and links that lead out of the folder. It asks before it extracts content that is much larger than the archive.
- **Many formats:** Read ZIP, 7z, RAR, tar, LZH, CAB, ISO, and more. Create ZIP, 7z, tar.gz, tar.xz, and tar.zst.
- **Change an archive:** Add, rename, and remove files in ZIP, 7z, and tar archives. Valise writes all changes at once, and moves the old archive to the Trash.
- **Passwords and parts:** Create encrypted ZIP and 7z archives, and split an archive into parts.

The user guide lists [all formats](docs/guide.md#formats).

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
| See the content of an archive | Drop the archive on the window, or press <kbd>⌘O</kbd> |
| See a file before you extract it | Select the file, and look at the details on the right |
| Extract some files | Select them, and click **Extract** |
| Extract everything | Press <kbd>⌘E</kbd> while nothing is selected |
| Extract to another folder | Press <kbd>⇧⌘E</kbd>, and select the folder |
| Correct garbled names | Click **Names**, and select the line with the correct names |
| Change the content of an archive | Press <kbd>⇧⌘A</kbd> to add files, or use the menu of an item. Then press <kbd>⌘S</kbd>. |
| Create an archive | Drop files on the first window, or press <kbd>⌘N</kbd> |
| Open archives with Valise by default | Press <kbd>⌘,</kbd>, and select **File types** |
| Find a command or a recent archive | Press <kbd>⌘K</kbd> |

The [user guide](docs/guide.md) explains all functions, all settings, and all keyboard shortcuts.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/encoding-dark.png">
  <img src="docs/images/encoding-light.png" alt="The question “Which names are correct?” with three names of the archive in each encoding. Only the line Japanese (Shift_JIS) shows readable names.">
</picture>

## Privacy

Valise contains no account, no telemetry, and no search for updates. It opens no network connection itself.

- **Links:** The command **Valise on GitHub** and the buttons **Website** and **License** open this repository in your browser.
- **Passwords:** Valise never saves a password. It forgets the password when you close the window.
- **Recent archives:** Valise stores the paths of up to 20 archives on your Mac. The list is in `~/Library/Preferences/io.github.seijikohara.valise.plist`, together with the settings.
- **Running operations:** `~/Library/Application Support/Valise` contains the path of the temporary folder of a running operation. After a crash, Valise uses it to move the replaced items back.

The user guide lists [everything that Valise stores](docs/guide.md#what-valise-stores).

## Performance

| Measurement | Value |
| --- | --- |
| Memory with an open archive | 26 MB |
| CPU time in 10 minutes without use | 0.01 seconds |
| Size of the app | 29 MB |

The values come from a release build on December 31, 2026. These conditions apply:

- **Mac:** Apple M2 Pro with 32 GB of memory and macOS 26.7.5.
- **Memory:** The physical footprint that the command `footprint` reports.
- **Archive:** A ZIP archive with 1,000 files. The display slept during the measurement.

## Limits

- **RAR:** Valise cannot create RAR archives, and it cannot open RAR archives with a password.
- **Changes inside an archive:** Valise changes ZIP, 7z, tar, tar.gz, tar.xz, and tar.zst. For other formats, split archives, and damaged archives, extract the files, and create a new archive.
- **ZIP with a password:** Valise uses AES-256. The Finder and the Windows Explorer cannot open such an archive.
- **Hidden names:** Only a 7z archive can hide the names of its files. A ZIP archive with a password shows them, and the targets of its links.
- **Previews:** Valise shows pictures (PNG, JPEG, GIF, WebP, and SVG) and text. It reads up to 8 MiB of a file, and shows up to 1 MiB of text. A GIF shows only its first picture.
- **Split archives:** Valise joins only the [naming schemes in the user guide](docs/guide.md#split-archives). It does not join, for example, a set of CAB files.
- **Metadata of the Mac:** Valise neither keeps nor restores the metadata of symbolic links. It ignores the access control lists of a downloaded archive, because they can give access to other users.
- **Volumes without a Trash:** Some volumes, such as network volumes, have no Trash. Valise asks before it deletes a replaced item on such a volume, and then starts the operation again.
- **Functions without a test by hand:** Only automated tests cover the drag to the Finder, the services, and the change of the default apps.
- **Languages:** The app is available only in English.

## Prior art

| Project | Idea |
| --- | --- |
| [The Unarchiver](https://theunarchiver.com) | One app that opens many formats and detects the encoding of the names |

Valise is an independent project. It contains no code from this product.

## License

- **Valise:** [MIT license](LICENSE)
- **Dependencies:** The app contains the licenses in `Contents/Resources/ThirdPartyLicenses.txt`.
