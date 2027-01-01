# Contribute to Valise

The document is for Rust developers who want to change Valise.

- **Language:** Valise is a native macOS app, written in Rust.
- **User interface:** [GPUI](https://gpui.rs) draws the windows on the GPU. The buttons, fields, dialogs, and other parts are components of [GPUI Kit](https://gpui-kit.com).
- **Data:** The app keeps the settings, the paths of the recent archives, and the size of the window in the user defaults of macOS.

## Build from source

You need [rustup](https://rustup.rs) and the Xcode Command Line Tools. `rust-toolchain.toml` selects the Rust version.

| Task | Command |
| --- | --- |
| Run the app | `cargo run --release` |
| Build `target/bundle/Valise.app` | `script/bundle` |
| Run the tests | `cargo test --workspace` |
| Run the linter | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| Check the documentation of the code | `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` |
| Format the code | `cargo fmt --all` |
| Render the images of the documentation | `cargo run -p valise --example screenshots -- docs/images` |
| Measure the core with your own files | `cargo run --release -p valise_core --example measure -- <folder or archive>...` |

- **Approval:** A build on your own Mac needs no approval.
- **Missing tools:** If the build fails with `xcrun: error: invalid active developer path`, run `xcode-select --install`.
- **Images:** The example `screenshots` draws windows with invented archives, and shows no window on the display.
- **Other states of the windows:** To draw the other states also, add `--all`. Select another folder for the additional images, such as `target/screenshots`.

With `cargo run`, the app has no bundle. The following functions work only in the app bundle:

- The files that the Finder sends to Valise
- The services
- The change of the default apps

To test the functions, build the bundle, and move the bundle to the **Applications** folder.

## Source code

The workspace has four crates:

| Crate | Content | Rule |
| --- | --- | --- |
| `crates/valise_libarchive` | A safe interface to the libarchive of macOS | `unsafe` code only for the calls to libarchive |
| `crates/valise_core` | The functions that read, test, extract, change, and create archives | No `unsafe` code, and no dependency on GPUI |
| `crates/valise_macos` | The calls to macOS: services, drag to the Finder, default apps, user defaults, Trash, and metadata of the Mac. The crate also finds a running instance, and asks before the app quits. | All other `unsafe` code, and no dependency on GPUI |
| `crates/valise` | The app: windows, menus, and settings | Calls to macOS only through `valise_macos` |

An extraction writes to a hidden folder first:

```mermaid
flowchart TD
    hidden["staging.rs creates a hidden folder in the target folder"]
    write["extract.rs creates the folders and then the files. safety.rs refuses dangerous paths."]
    links["extract.rs creates the links, and removes each link that leads out of the folder"]
    restore["extract.rs restores the times, the permissions, and the metadata of the Mac"]
    move["The existing items move to the hidden folder, and the extracted items take their place"]
    trash{"Does the Trash accept the existing items?"}
    finish["The hidden folder disappears"]
    back["All items move back, and the app shows the reason or asks before a deletion"]
    hidden --> write --> links --> restore --> move --> trash
    trash -- Yes --> finish
    trash -- No --> back
```

A change of an archive also writes to a hidden folder, and ends with the same last steps.

### Files outside the crates

| Path | Content |
| --- | --- |
| `resources/Info.plist` | Declares the types of archives and the services |
| `script/bundle` | Creates and signs the app bundle |
| `script/third-party-licenses` | Collects the licenses of the dependencies for the app bundle |
| `script/fetch-rar-archives` | Downloads RAR archives of other projects for the tests in CI |
| `.github/workflows/ci.yml` | Checks each pull request and each commit on `develop` |
| `.github/workflows/build.yml` | Tests a commit and builds the app bundle for the workflows `nightly.yml` and `release.yml` |
| `.github/workflows/nightly.yml` | Replaces the nightly build |
| `.github/workflows/release.yml` | Publishes a release |

### Modules

| Module | Content |
| --- | --- |
| `valise_core/src/archive.rs` | Contains `Archive`, the entry point for reading |
| `valise_core/src/extract.rs` | Writes the files to a hidden folder, and moves the files to their place at the end |
| `valise_core/src/safety.rs` | Decides which paths and links Valise refuses |
| `valise_core/src/staging.rs` | Creates the hidden folders, and moves replaced items back after a crash |
| `valise_core/src/mac_metadata.rs` | Finds and names the items with Finder tags and other metadata of the Mac |
| `valise_core/src/encoding.rs` | Detects the encoding of the names |
| `valise_core/src/volumes.rs` | Finds and joins the parts of a split archive |
| `valise_core/src/format` | Reads each format |
| `valise_core/src/format/rar` | Reads the headers of RAR archives, decrypts the data for libarchive, and compares the files with their checksums |
| `valise_core/src/create` | Creates each format, splits archives, and checks the names for Windows |
| `valise_core/src/edit` | Collects the changes of an archive, writes the changes to a separate file, and checks the file before the replacement |
| `valise/src/windows.rs` | Decides which window opens for a file |
| `valise/src/work.rs` | Runs long operations outside the main thread, and asks before a window closes during an operation or with unsaved changes |
| `valise/src/desktop.rs` | Separates the windows from macOS, so the tests can replace macOS |
| `valise/src/model` | Holds the state of the windows |
| `valise/src/ui` | Draws the windows with the components of GPUI Kit |
| `valise/src/ui/elements.rs` | Contains the elements that several windows share |
| `valise/src/ui/chrome.rs` | Contains the frame of all windows: the common commands, the title bar, and the return of the focus after a button disappears |
| `valise/src/ui/repeats.rs` | Ignores the repetitions of a held key after the key moved the focus into a field |

### Libraries for the formats

| Library | Formats that the library reads |
| --- | --- |
| The crate `zip` | ZIP |
| The crate `sevenz-rust2` | 7z |
| `/usr/lib/libarchive.2.dylib`, a part of macOS | All other formats |
| The module `format/rar`, and the crates `aes`, `cbc`, `hmac`, `sha1`, `sha2`, `flate2`, and `blake2s_simd` | The headers, the encryption, and the checksums of RAR |

- **Security:** Archives are untrusted input, so security fixes for the readers are important. Valise uses the libarchive of macOS, because Apple delivers the fixes with the updates of macOS. A fix then needs no release of Valise.
- **No header:** The SDK contains no header for libarchive. `valise_libarchive/src/ffi.rs` declares the functions that Valise uses.
- **Zstandard and LZ4:** The libarchive of macOS does not support the two compressions. `valise_core` decodes both with Rust crates before libarchive reads the data.
- **RAR with a password:** libarchive cannot decrypt RAR archives. `valise_core` decrypts the headers and the data, and libarchive decompresses the data.
- **Sources for RAR:** `format/rar/mod.rs` names the descriptions of the format that the code follows. Add no code from UnRAR, and no code that comes from UnRAR.

### Rules for a change

- **No `unsafe` code in the core:** `valise_core` forbids `unsafe` code. Add a call to macOS to `valise_macos`.
- **A reason for each `unsafe` block:** Describe in a `SAFETY` comment why the call is correct.
- **No write outside the target folder:** Each path from an archive goes through `safety.rs`. Never write through a symbolic link.
- **No unfinished files:** Write to a hidden folder or a temporary file first. An error or a stop leaves nothing in the target folder.
- **No replacement without a question:** Ask the user before you replace or delete an item.
- **Trash as the last step:** An extraction, a creation, or a change of an archive moves the replaced items to the Trash as its last step. If the volume has no Trash, ask again before you delete the items.
- **No saved password:** Never write a password to a file, a setting, or the log.
- **No network:** The app opens no connection itself.
- **One list of types:** `FILE_TYPES` in `model/file_types.rs`, `ARCHIVES` in `model/kind.rs`, and `Info.plist` must agree.
- **One name for each service:** `Info.plist` and `valise_macos/src/services.rs` must agree. A test compares the names.
- **An attack in the tests:** If you change a rule for paths or links, add a malicious archive to `valise_core/tests/integration/attacks.rs`.
- **No change to the Mac of the developer:** The tests write only to temporary folders and to their own user defaults. The tests change no default app.
- **A next step in each error:** Describe the cause in plain words, and tell the user what to do.
- **Invented names in tests and images:** Never add real names, paths, or archives of your Mac to the repository.

The [description of the test archives](crates/valise_core/tests/fixtures/README.md) lists the origin and the license of each test archive.

### Test by hand

The automated tests replace the Finder and the other apps. Test the following functions by hand in an app bundle:

- The drag of files from the list to the Finder
- The services **Extract with Valise** and **Compress with Valise**
- The switches on the page **File types** of the settings
- A double-click on an archive in the Finder
- The command **Quit** of the Dock and a logout during an extraction

## Components and dependencies

- **Components:** Build the window with the components of [GPUI Kit](https://gpui-kit.com). Create an own element only if GPUI Kit has no component with the function, and describe the reason in a comment.
- **Versions:** Keep each crate at its latest version. The command `cargo update --dry-run --verbose` lists the crates with a newer version.
- **Older versions:** If another crate needs an older version, write the reason above the entry in `Cargo.toml`.
- **Unused crates:** Remove each crate and each feature that the code does not use.

## Sign the app with your own certificate

By default, `script/bundle` creates an ad hoc signature, so macOS cannot recognize two builds as the same app.
Each build can need the permissions again.

A certificate from your own keychain gives your builds the same identity on your own Mac:

1. Open **Keychain Access**, and select **Keychain Access** > **Certificate Assistant** > **Create a Certificate**.
2. Enter a name, such as `Valise Development`.
3. Select the identity type **Self Signed Root**.
4. Select the certificate type **Code Signing**.
5. Run the script with the name of the certificate:

   ```sh
   CODESIGN_IDENTITY="Valise Development" script/bundle
   ```

> [!CAUTION]
> Never add a certificate or its private key to the repository.

## Branches

| Branch | Content | Effect of each new commit |
| --- | --- | --- |
| `develop` | The latest state. `develop` is the default branch. | A workflow replaces the prerelease `nightly`. |
| `main` | The released state | A workflow publishes a release with a new tag. |

To submit a change:

1. Create a branch from `develop`.
2. Write the commit messages in the format of [Conventional Commits](https://www.conventionalcommits.org).
3. Open a pull request to `develop`.
4. After the check succeeds, merge the pull request with **Squash and merge** or **Rebase and merge**.

## Publish a release

1. Open a pull request from `develop` to `main`:

   ```sh
   gh pr create --base main --head develop --title "Release" --body ""
   ```

2. After the check succeeds, merge the pull request with **Create a merge commit**.

The release workflow then tests the commit, builds the app, and creates the tag and the release.

- **Format of the tag:** `vYYYY.MM.DD-N`, for example `v2026.12.28-1`
- **Date:** The date in Japan at the start of the workflow
- **Number:** `N` counts the releases of the date and starts at 1.

| Situation | Action |
| --- | --- |
| You want to build the same commit again. | Run `gh workflow run release.yml --ref main`. The release gets the next number. |
| You want to update the cask before the daily update of the [Homebrew tap](https://github.com/seijikohara/homebrew-tap). | Run `gh workflow run update.yml --repo seijikohara/homebrew-tap`. |
| The release workflow fails. | Correct the cause, and run the workflow again. A failed workflow publishes no release. |
| The nightly workflow fails. | Correct the cause, and run the workflow again. The previous nightly build stays available. |

## Protected branches and tags

[Rulesets](https://github.com/seijikohara/valise/rules) protect the branches and the release tags.
The rules apply to everyone, including administrators.

| Ruleset | Target | Rules |
| --- | --- | --- |
| `develop` | `develop` | No deletion and no force push. A change needs a pull request, a successful check, and a linear history. |
| `main` | `main` | No deletion and no force push. A change needs a pull request, a successful check, and a merge commit. |
| `release tags` | `v*` | Nobody can move or delete a tag. |

The tag `nightly` has no protection, because each nightly build moves the tag.

## Write the documents

The [document standard](https://github.com/seijikohara/homebrew-tap/blob/main/docs/document-standard.md) applies to all apps of the Homebrew tap.
The most important rules:

- **Sentences:** Write one fact in each sentence, in the active voice, with at most 25 words.
- **Nouns:** Repeat the noun instead of a demonstrative such as `this` or `those`.
- **Facts:** State measured values and conditions. Do not state an opinion or a guess.
- **Form:** Prefer a list or a table to a long explanation.
- **README:** Describe what the app does for its user. Technical elements belong in `CONTRIBUTING.md`.
