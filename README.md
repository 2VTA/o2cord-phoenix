# o2cord for Phoenix

The source of the Phoenix part of [o2cord](https://github.com/2VTA/o2cord): `o2cord.dll` and `o2cord-phoenix.exe`, which add o2cord to Discord Phoenix on Windows. You don't need this page to use it. Get the installer from the [o2cord releases](https://github.com/2VTA/o2cord/releases/latest) and pick **Phoenix**.

## Made from Sunbird

This is a changed copy of [Sunbird](https://github.com/sunbird-tools/sunbird) by the Sunbird authors, taken at commit `218e52f` and changed since 11 December 2026. Most of the work here is theirs. It is not made or supported by them, so please don't report problems with it there.

What o2cord changed:

- Removed: the access gate bypass, the staff unlock, the debug shell, and everything that talks to Sunbird's servers (catalog, updater).
- Added: our own launcher (`crates/o2cord-launcher`), No Tracking (Discord's usage events, counters and crash reports stay on the computer), and pictures of our own for profile badges and banners.
- Changed: the names, the settings page, and where the files and the log live.

The first commit here is Sunbird's code as it was; every change of ours is its own commit after it. Sunbird's own history and authors are in [its repository](https://github.com/sunbird-tools/sunbird).

## Build

Windows, with Rust, Visual Studio 2022 Build Tools and LLVM (`clang-cl` in `PATH`):

```
cargo build --release -p phoenix-loader -p o2cord-launcher
```

`phoenix.dll` is the file the installer ships as `o2cord.dll`.

## Licence

[EUPL-1.2](LICENSE), the same as Sunbird. Discord is a trademark of Discord Inc.; this project is not affiliated with it.
