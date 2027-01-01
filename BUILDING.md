# Build YTMusic yourself

## Mac

Works on Apple silicon and Intel, macOS 12.3 or newer. It needs about 5 GB of free
space besides Apple's tools. Open **Terminal** and go through these one at a time.

1. Install Apple's command line tools. Click **Install** in the window that appears and
   wait until it's done. If it says they're already installed, that's fine.

   ```sh
   xcode-select --install
   ```

2. Install Rust. Press Return when it asks. Then **close Terminal and open it again**.

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

3. Install Tauri's builder. This takes a few minutes.

   ```sh
   cargo install tauri-cli --version "^2" --locked
   ```

4. Get the source, and the programs YTMusic uses.

   ```sh
   git clone https://github.com/peltekovski/ytmusic.git
   cd ytmusic
   sh scripts/fetch-tools.sh
   ```

5. Build it. The first time takes several minutes.

   ```sh
   cd src-tauri
   cargo tauri build
   ```

6. Put it in Applications and open it.

   ```sh
   cp -R target/release/bundle/macos/YTMusic.app /Applications/
   open /Applications/YTMusic.app
   ```

Because you built it on your own Mac, macOS opens it without a warning. If you send the
finished app to another Mac, that one will block it, as it isn't signed by Apple.

**When a new version is out**, YTMusic says so on the left. Quit it, then in the
`ytmusic` folder:

```sh
git pull
sh scripts/fetch-tools.sh
cd src-tauri
cargo tauri build
rm -rf /Applications/YTMusic.app
cp -R target/release/bundle/macos/YTMusic.app /Applications/
```

Your settings and history are kept; they live in
`~/Library/Application Support/com.peltekovski.ytmusic`.

## Windows

There is a ready [installer](https://github.com/peltekovski/ytmusic-releases/releases/latest).
To build it yourself, install [Rust](https://rustup.rs) with the Visual Studio C++
build tools it offers, then in PowerShell:

```powershell
cargo install tauri-cli --version "^2" --locked
git clone https://github.com/peltekovski/ytmusic.git
cd ytmusic
powershell -ExecutionPolicy Bypass -File scripts\fetch-tools.ps1
cd src-tauri
cargo tauri build
```

The installer is in `target\release\bundle\nsis`.

## While changing the code

In `src-tauri`:

```sh
cargo tauri dev                          # run it from source
cargo test                               # quick tests
cargo test -- --ignored --skip survey --skip dump   # real downloads, about 40 s
```

Every push is built and tested on Windows and on a Mac by GitHub.
