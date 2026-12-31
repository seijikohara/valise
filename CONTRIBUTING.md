# Contribute to Valise

This document is for Rust developers who want to change Valise.

## Build from source

You need [rustup](https://rustup.rs) and the Xcode Command Line Tools.
`rust-toolchain.toml` selects the Rust version.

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

A build on your own Mac needs no approval.
If the build fails with `xcrun: error: invalid active developer path`, run `xcode-select --install`.

`cargo run` starts the app without an app bundle. The app then cannot receive files from the Finder, offer services, or become a default app.
To test these functions, build the bundle, and move it to the **Applications** folder.

The example `screenshots` draws windows with invented archives, and shows no window on the display.
Add `--all` to draw the other states of the windows too. Use another folder for them, such as `target/screenshots`.

## Source code

| Path | Content |
| --- | --- |
| `crates/valise_libarchive` | A safe interface to the libarchive of macOS |
| `crates/valise_core` | Reads, tests, extracts, changes, and creates archives. It contains no `unsafe` code and does not depend on GPUI. |
| `crates/valise_macos` | The calls to macOS: services, drag to the Finder, default apps, settings, Trash, metadata of the Mac, the single running app, and the question before the app quits. It does not depend on GPUI. |
| `crates/valise` | The app: windows, menus, and settings |
| `resources/Info.plist` | Declares the types of archives and the services |
| `script/bundle` | Creates and signs the app bundle |
| `script/third-party-licenses` | Collects the licenses of the dependencies for the app bundle |
| `.github/workflows/ci.yml` | Checks each pull request and each commit on `develop` |
| `.github/workflows/build.yml` | Tests a commit and builds the app bundle for the next two workflows |
| `.github/workflows/nightly.yml` | Replaces the nightly build |
| `.github/workflows/release.yml` | Publishes a release |

These modules contain the most important decisions:

| Module | Content |
| --- | --- |
| `valise_core/src/archive.rs` | Contains `Archive`, the entry point for reading |
| `valise_core/src/extract.rs` | Writes the files to a hidden folder, and moves them to their place at the end |
| `valise_core/src/safety.rs` | Decides which paths and links Valise refuses |
| `valise_core/src/staging.rs` | Creates the hidden folders, and moves replaced items back after a crash |
| `valise_core/src/mac_metadata.rs` | Finds and names the items with Finder tags and other metadata of the Mac |
| `valise_core/src/encoding.rs` | Detects the encoding of the names |
| `valise_core/src/volumes.rs` | Finds and joins the parts of a split archive |
| `valise_core/src/format` | Reads each format |
| `valise_core/src/create` | Creates each format, splits archives, and checks the names for Windows |
| `valise_core/src/edit` | Collects the changes of an archive, writes them to a separate file, and checks the file before the replacement |
| `valise/src/windows.rs` | Decides which window opens for a file |
| `valise/src/work.rs` | Runs long operations outside of the main thread, and asks before a window closes during an operation or with unsaved changes |
| `valise/src/desktop.rs` | Separates the windows from macOS, so the tests can replace macOS |
| `valise/src/model` | Holds the state of the windows |
| `valise/src/ui` | Draws the windows |

### Libraries for the formats

| Library | Formats |
| --- | --- |
| The crate `zip` | ZIP |
| The crate `sevenz-rust2` | 7z |
| `/usr/lib/libarchive.2.dylib`, a part of macOS | All other formats |

Valise uses the libarchive of macOS instead of its own copy.
Archives are untrusted input, so security fixes for their readers are important.
Apple delivers these fixes with the updates of macOS, without a new release of Valise.

This decision has two effects:

- The SDK contains no header for this library. `valise_libarchive/src/ffi.rs` declares the functions that Valise uses.
- The library of macOS has no support for Zstandard and LZ4. `valise_core` decodes both with Rust crates first.

### Rules for a change

- **No `unsafe` code in the core:** `valise_core` forbids it. Add a call to macOS to `valise_macos`.
- **No write outside of the target folder:** Each path from an archive goes through `safety.rs`. Never write through a symbolic link.
- **No unfinished files:** Write to a hidden folder or a temporary file first. An error or a stop leaves nothing in the target folder.
- **No replacement without a question:** Ask the user before you replace or delete an item. An extraction, a creation, or a change of an archive moves the replaced items to the Trash as its last step. If the Trash refuses them, ask again before you delete them.
- **No saved password:** Never write a password to a file, a setting, or the log.
- **No network:** The app opens no connection itself.
- **One list of types:** `FILE_TYPES` in `model/file_types.rs`, `ARCHIVES` in `model/kind.rs`, and `Info.plist` must agree.
- **One name for each service:** `Info.plist` and `valise_macos/src/services.rs` must agree. A test compares them.
- **An attack in the tests:** If you change a rule for paths or links, add a malicious archive to `valise_core/tests/integration/attacks.rs`.
- **No change to the Mac of the developer:** The tests write only to temporary folders and to their own user defaults. They change no default app.
- **A next step in each error:** Describe the cause in plain words, and tell the user what to do.
- **Invented names in tests and images:** Never add real names, paths, or archives of your Mac to the repository.
- **A reason for each `unsafe` block:** Describe in a `SAFETY` comment why the call is correct.

[The description of the test archives](crates/valise_core/tests/fixtures/README.md) lists their origin and their licenses.

### Test by hand

The automated tests replace the Finder and the other apps. Test these functions by hand in an app bundle:

- The drag of files from the list to the Finder
- The services **Extract with Valise** and **Compress with Valise**
- The switches in the section **File types** of the settings
- A double-click on an archive in the Finder
- The command **Quit** of the Dock and a logout during an extraction

## Sign the app with your own certificate

By default, `script/bundle` creates an ad hoc signature.
macOS cannot recognize two builds with an ad hoc signature as the same app, so each build can need the permissions again.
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
