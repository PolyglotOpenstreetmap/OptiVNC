# OptiVNC mobile

Connect to an SFTP server with its hostname, port, username, and password.
On first use, compare the fingerprint with a trusted source before
approving it. If the fingerprint changes, verify the change with the
server administrator before using **Forget fingerprint** to start a new
verification.

The **Local** pane contains the app's files. **Import** copies files chosen
from the system picker, and **Share** passes a local file to the system
share sheet. Select a local file to upload it or a remote file to download
it. You can open folders, create folders, and delete files and empty
folders in both panes. Transfer status shows when a file is in progress
and how many bytes were transferred on completion.

The app remembers the last endpoint. It stores the verified fingerprint
in secure storage and saves the password there if you enable **Remember
password**. Mobile VNC viewing is outside this SFTP screen.

## Android

Install Flutter 3.50 or newer, the Android SDK and NDK, and
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk). The Gradle runner uses
the Flutter defaults for the Android SDK and NDK. From the repository
root, build the Rust library for the Android ABIs you want to package:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
nice cargo ndk -t arm64-v8a -t x86_64 -o mobile/android/app/src/main/jniLibs build --release -p optivnc_ffi
cd mobile
flutter pub get
flutter build apk --debug --target-platform android-arm64,android-x64
```

For an ARM64 phone only, use `-t arm64-v8a` and
`--target-platform android-arm64`. The app opens the packaged
`liboptivnc_ffi.so`. Use your own app ID for distribution.

Release builds are unsigned unless `mobile/android/key.properties` (ignored by
git) sets `storeFile` (relative to `mobile/android`), `storePassword`,
`keyAlias` and `keyPassword` for your own keystore.

## iOS

On macOS with Xcode and Flutter 3.50 or newer, build the Rust static archive
from the repository root and copy it to the path used by the Xcode runner:

```sh
rustup target add aarch64-apple-ios
nice cargo build --release -p optivnc_ffi --target aarch64-apple-ios
mkdir -p mobile/ios/RustLibraries/device
cp target/aarch64-apple-ios/release/liboptivnc_ffi.a mobile/ios/RustLibraries/device/
cd mobile
flutter pub get
flutter build ios --no-codesign
```

For an Apple Silicon simulator, build for `aarch64-apple-ios-sim` and put
the archive in `mobile/ios/RustLibraries/simulator` before running
`flutter build ios --simulator`. For an Intel simulator use
`x86_64-apple-ios`. The runner links the corresponding archive into the
app and exposes the bridge symbols. Configure an Apple team and bundle
identifier in Xcode before installing on a device.
