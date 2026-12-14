# o2cord for Phoenix

The source of the Phoenix part of [o2cord](https://github.com/2VTA/o2cord): `o2cord.dll` and `o2cord-phoenix.exe`, which add o2cord to Discord Phoenix on Windows. You don't need this page to use it. Get the installer from the [o2cord releases](https://github.com/2VTA/o2cord/releases/latest) and pick **Phoenix**.

The code is from Sunbird, changed by o2cord since 11 December 2026.

What o2cord changed:

- Removed: the access gate bypass, the staff unlock, the debug shell, and the old catalog and updater.
- Added: our own launcher (`crates/o2cord-launcher`), No Tracking (Discord's usage events, counters and crash reports stay on the computer), and pictures of our own for profile badges and banners.
- Changed: the names, the settings page, and where the files and the log live.

## Build

Windows, with Rust, Visual Studio 2022 Build Tools and LLVM (`clang-cl` in `PATH`):

```
cargo build --release -p phoenix-loader -p o2cord-launcher
```

`phoenix.dll` is the file the installer ships as `o2cord.dll`.

## Licence

[EUPL-1.2](LICENSE). Discord is a trademark of Discord Inc.; this project is not affiliated with it.
