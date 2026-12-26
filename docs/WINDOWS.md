# Windows 11 editor

The Windows x64 edition uses the same library format, publisher and CD audio
converter as the Mac edition. No conversion of an existing Chronos library is
needed when moving it between platforms. Select the library's current drive
and folder after moving it; the last-opened path is specific to each computer.

## Install

Run the generated `PCE Game Editor_*_x64-setup.exe` installer. It installs for
the current Windows user and offers English and French installer languages.
It checks Microsoft WebView2 and downloads its bootstrapper if the runtime is
missing. This download requires an Internet connection; importing and editing
local games does not.

Settings and cached BIOS files are kept in the user's application directories,
outside the installed executable. Configure CD BIOS in **Settings**, select
the `.cue` to convert a CD image, or import an existing `.pcd` directly.
Never select just one audio/data `.bin` from a multi-track CD.

## Build locally

Install Rust with the MSVC toolchain, Node.js, Visual Studio C++ Build Tools,
CMake and Ninja. The **Desktop development with C++** workload contains the last
two; use its developer prompt so that they are found. No private repository is
needed.

```powershell
$env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
cd editor
npm ci
cargo test --workspace --locked
npm run build -- --ci --bundles nsis -- --locked
```

`editor/.cargo/config.toml` holds the settings that the bundled Opus sources need.
The platform-specific `src-tauri/tauri.windows.conf.json` selects NSIS; the Mac
configuration continues to produce an application bundle.

## Automated builds

`editor-windows.yml` builds the installer and a portable program on every change to
the editor application. Download them from the run on the Actions page.

The job runs the editor application's own tests, builds the installer, installs it
into a temporary directory, and checks that the actual application opens a
responsive main window. Its artifact is `chronos-editor-windows-x64`. The library
crates and the frontend have their own workflows; see [CI](CI.md).

The hosted Windows runner is Windows Server 2022. Its automated checks are not
a complete Windows 11 user-session test. Before distributing a release, test
opening a library, importing a CUE/PCD and BIOS, viewing saves, publishing to a
FAT32 USB stick, and restarting the editor to confirm settings persist.

The workflow produces build artifacts; it does not create a public release. The installer currently has no publisher
certificate. No ROM, BIOS or console dump is included in the artifacts.
